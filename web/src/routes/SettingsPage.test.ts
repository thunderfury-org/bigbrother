// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type { ConfigResponse, IntegrationCheckResult, Pan123AuthStatus } from '../lib/api';
import SettingsPage from './SettingsPage.svelte';

function makeConfigResponse(overrides?: Partial<ConfigResponse>): ConfigResponse {
  const unconfiguredSecret = { configured: false, preview: null };
  const base: ConfigResponse = {
    config_path: '/tmp/data/config/config.yaml',
    pending_restart_sections: [],
    readonly_sections: ['console'],
    sections: {
      drives: [
        {
          id: 'pan123-main',
          name: '主 123 网盘',
          provider: 'pan123',
          enabled: true,
          priority: 100,
          remote_path: '/Media',
          username: '13800000000',
          password: { configured: true, preview: null },
          auth_server_base_url: 'https://api.oplist.org',
        },
      ],
      pan115: { request_interval_ms: 1500 },
      pan1: { base_url: 'https://123panfx.com', cookie: unconfiguredSecret, reply_message: '' },
      tmdb: { api_key: unconfiguredSecret },
      openai: { api_key: unconfiguredSecret, base_url: '', model: '' },
      telegram: { bot_token: unconfiguredSecret, user_id: 0, api_url: null },
      library: { local_path: '/tmp/media' },
      emby: {
        enable: false,
        server_url: null,
        api_key: unconfiguredSecret,
        path_mapping: { local_prefix: '', emby_prefix: '' },
      },
      media_server: {
        host: '127.0.0.1',
        port: 3100,
        advertise_base_url: null,
        effective_advertise_base_url: 'http://127.0.0.1:3100',
        strm_path_prefix: '/d',
      },
      emby_proxy: {
        enable: false,
        host: '127.0.0.1',
        port: 8097,
        upstream_base_url: null,
        api_key: unconfiguredSecret,
      },
      console: { enable: true, host: '127.0.0.1', port: 3200, readonly: true },
    },
  };
  return { ...base, ...overrides };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('SettingsPage pan123 drive auth UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
    window.history.replaceState(null, '', '/settings');
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    window.history.replaceState(null, '', '/settings');
  });

  test('renders attention alert only when unauthorized or expired, not when unconfigured', async () => {
    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeConfigResponse());
      if (url === '/api/drives/pan123-main/auth') {
        const status: Pan123AuthStatus = {
          credentials_configured: false,
          status: 'unconfigured',
          expires_at: null,
          has_refresh_token: false,
          last_check: null,
        };
        return jsonResponse(status);
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    const first = render(SettingsPage);
    await screen.findByRole('article', { name: '123 云盘授权状态' });
    expect(screen.queryByRole('status')).toBeNull();
    first.unmount();

    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeConfigResponse());
      if (url === '/api/drives/pan123-main/auth') {
        const status: Pan123AuthStatus = {
          credentials_configured: true,
          status: 'expired',
          expires_at: '2026-01-01T00:00:00Z',
          has_refresh_token: true,
          last_check: null,
        };
        return jsonResponse(status);
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const banner = await screen.findByRole('status');
    expect(banner.textContent).toContain('123 云盘访问令牌已过期');
  });

  test('handles test connection, inline clear confirmation, failure rendering, and dirty-gated config save', async () => {
    let authState: Pan123AuthStatus = {
      credentials_configured: true,
      status: 'unauthorized',
      expires_at: null,
      has_refresh_token: false,
      last_check: null,
    };
    let resolveTest: ((value: Response) => void) | undefined;
    let authFetchCount = 0;
    let clearCallCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/drives/pan123-main' && method === 'PUT') {
        const updated = makeConfigResponse();
        if (updated.sections.drives[0].provider === 'pan123') {
          updated.sections.drives[0].username = '13900000000';
        }
        return jsonResponse(updated);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        authFetchCount += 1;
        return jsonResponse(authState);
      }
      if (url === '/api/drives/pan123-main/auth/test' && method === 'POST') {
        return await new Promise<Response>((resolve) => {
          resolveTest = resolve;
        });
      }
      if (url === '/api/drives/pan123-main/auth/reauthorize' && method === 'POST') {
        const failStatus: Pan123AuthStatus = {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          last_check: {
            action: 'reauthorize',
            ok: false,
            checked_at: '2026-12-14T07:50:00Z',
            message: '重新授权失败',
            error: 'unauthorized: bad password',
            root_entry_count: null,
          },
        };
        return jsonResponse(
          { error: 'unauthorized: bad password', drive_auth: failStatus },
          401,
        );
      }
      if (url === '/api/drives/pan123-main/auth/cache/clear' && method === 'POST') {
        clearCallCount += 1;
        authState = {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          last_check: null,
        };
        return jsonResponse(authState);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const driveAuthCard = await screen.findByRole('article', { name: '123 云盘授权状态' });
    expect((await screen.findByRole('status')).textContent).toContain('123 云盘尚未完成授权');
    expect(authFetchCount).toBe(1);

    const testBtn = within(driveAuthCard).getByRole('button', {
      name: '测试连接',
    }) as HTMLButtonElement;
    const reauthBtn = within(driveAuthCard).getByRole('button', {
      name: '重新授权',
    }) as HTMLButtonElement;
    const clearBtn = within(driveAuthCard).getByRole('button', {
      name: '清除令牌缓存',
    }) as HTMLButtonElement;

    // Pending lock during test connection
    await fireEvent.click(testBtn);
    await waitFor(() => {
      expect(testBtn.disabled).toBe(true);
      expect(reauthBtn.disabled).toBe(true);
      expect(clearBtn.disabled).toBe(true);
    });

    authState = {
      credentials_configured: true,
      status: 'authorized',
      expires_at: '2027-01-01T00:00:00Z',
      has_refresh_token: true,
      last_check: {
        action: 'test',
        ok: true,
        checked_at: '2026-12-14T07:50:00Z',
        message: 'OpenAPI 连接正常，根目录共 4 个条目',
        error: null,
        root_entry_count: 4,
      },
    };
    resolveTest!(jsonResponse(authState));

    await screen.findByText('OpenAPI 连接正常，根目录共 4 个条目');
    expect(screen.queryByRole('status')).toBeNull();
    expect(within(driveAuthCard).getByText('已持有')).toBeTruthy();

    // Failed reauthorize surfaces error once in check box without duplicate alert banner
    await fireEvent.click(reauthBtn);
    const errNodes = await screen.findAllByText('unauthorized: bad password');
    expect(errNodes).toHaveLength(1);
    expect(screen.queryByRole('alert')).toBeNull();

    // Clear token cache requires inline two-step confirmation
    await fireEvent.click(within(driveAuthCard).getByRole('button', { name: '清除令牌缓存' }));
    expect(clearCallCount).toBe(0);
    await fireEvent.click(within(driveAuthCard).getByRole('button', { name: '取消' }));
    expect(clearCallCount).toBe(0);

    await fireEvent.click(within(driveAuthCard).getByRole('button', { name: '清除令牌缓存' }));
    await fireEvent.click(within(driveAuthCard).getByRole('button', { name: '确认清除' }));
    await waitFor(() => {
      expect(clearCallCount).toBe(1);
    });

    // Pan123 credential form Save button is disabled until edited
    const pan123Form = screen.getByRole('form', { name: '123 云盘凭据' });
    const saveBtn = within(pan123Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);

    const usernameInput = within(pan123Form).getByLabelText('账号') as HTMLInputElement;
    await fireEvent.input(usernameInput, { target: { value: '13900000000' } });
    expect(saveBtn.disabled).toBe(false);
    expect(testBtn.disabled).toBe(true);
    expect(within(driveAuthCard).getByText('凭据有未保存更改，请先保存后再测试或重新授权')).toBeTruthy();

    await fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(authFetchCount).toBe(2);
      expect(saveBtn.disabled).toBe(true);
    });
  });
});

describe('SettingsPage integration connectivity, dirty locking, secret visibility, and navigation', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
    window.history.replaceState(null, '', '/settings');
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    window.history.replaceState(null, '', '/settings');
  });

  test('tests all 5 integrations with pending lock, dirty lock, save reset, and secret draft reveal', async () => {
    let resolvePan1Test: ((value: Response) => void) | undefined;
    let pan1CallCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/config/pan1' && method === 'PUT') {
        const updated = makeConfigResponse();
        updated.sections.pan1.reply_message = '感谢分享';
        return jsonResponse(updated);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: false,
          status: 'unconfigured',
          expires_at: null,
          has_refresh_token: false,
          last_check: null,
        } satisfies Pan123AuthStatus);
      }
      if (url === '/api/integrations/pan1/test' && method === 'POST') {
        pan1CallCount += 1;
        return await new Promise<Response>((resolve) => {
          resolvePan1Test = resolve;
        });
      }
      if (url === '/api/integrations/tmdb/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'tmdb',
          ok: false,
          checked_at: '2026-12-14T08:00:00Z',
          message: '配置未完成',
          details: null,
          error: 'invalid parameter: 未配置 TMDB API Key',
        };
        return jsonResponse(res, 400);
      }
      if (url === '/api/integrations/openai/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'openai',
          ok: true,
          checked_at: '2026-12-14T08:00:00Z',
          message: 'OpenAI 连接正常，模型「gpt-4o-mini」可用',
          details: {
            kind: 'openai',
            model: 'gpt-4o-mini',
            listed_models_count: 5,
            model_listed: true,
          },
          error: null,
        };
        return jsonResponse(res);
      }
      if (url === '/api/integrations/telegram/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'telegram',
          ok: true,
          checked_at: '2026-12-14T08:00:00Z',
          message: 'Telegram 机器人连接正常（@demo_bot）',
          details: {
            kind: 'telegram',
            bot_id: 99,
            username: 'demo_bot',
            first_name: 'Demo',
          },
          error: null,
        };
        return jsonResponse(res);
      }
      if (url === '/api/integrations/emby/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'emby',
          ok: false,
          checked_at: '2026-12-14T08:00:00Z',
          message: '鉴权失败',
          details: null,
          error: 'unauthorized: Emby 认证失败或凭据无效 (401/403)',
        };
        return jsonResponse(res, 401);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const pan1Form = await screen.findByRole('form', { name: '123 分享社区' });

    // Clean form keeps save disabled and omits discard button
    const pan1SaveBtn = within(pan1Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement;
    expect(pan1SaveBtn.disabled).toBe(true);
    expect(within(pan1Form).queryByRole('button', { name: '放弃修改' })).toBeNull();

    // 1. Pan1 test with pending lock
    const pan1TestBtn = within(pan1Form).getByRole('button', {
      name: '测试连接',
    }) as HTMLButtonElement;
    await fireEvent.click(pan1TestBtn);
    await waitFor(() => {
      expect(pan1TestBtn.disabled).toBe(true);
    });
    await fireEvent.click(pan1TestBtn);
    expect(pan1CallCount).toBe(1);
    await within(pan1Form).findByText('正在测试已保存配置的连通性…');

    resolvePan1Test!(
      jsonResponse({
        target: 'pan1',
        ok: true,
        checked_at: '2026-12-14T08:00:00Z',
        message: '123 分享社区连接正常，Cookie 已登录（uid=25729）',
        details: { kind: 'pan1', uid: 25729 },
        error: null,
      } satisfies IntegrationCheckResult),
    );
    await within(pan1Form).findByText('UID: 25729');
    expect(pan1TestBtn.disabled).toBe(false);

    // Secret field reveals eye toggle ONLY for new draft input
    const cookieInput = within(pan1Form).getByLabelText('会话 Cookie') as HTMLInputElement;
    expect(cookieInput.type).toBe('password');
    expect(within(pan1Form).queryByRole('button', { name: '显示输入内容' })).toBeNull();

    await fireEvent.input(cookieInput, { target: { value: 'bbs_sid=draft' } });
    const eyeBtn = within(pan1Form).getByRole('button', { name: '显示输入内容' });
    await fireEvent.click(eyeBtn);
    expect(cookieInput.type).toBe('text');
    await fireEvent.click(within(pan1Form).getByRole('button', { name: '隐藏输入内容' }));
    expect(cookieInput.type).toBe('password');

    // Editing locks test connection and surfaces explicit save prompt
    await fireEvent.click(within(pan1Form).getByRole('button', { name: '放弃修改' }));
    expect(cookieInput.value).toBe('');
    expect(within(pan1Form).queryByRole('button', { name: '显示输入内容' })).toBeNull();

    const replyInput = within(pan1Form).getByLabelText('自动回复文案') as HTMLInputElement;
    await fireEvent.input(replyInput, { target: { value: '感谢分享' } });
    expect(pan1SaveBtn.disabled).toBe(false);
    expect(pan1TestBtn.disabled).toBe(true);
    expect(within(pan1Form).getByText('请先保存更改后再测试')).toBeTruthy();

    // Save clears dirty lock and stale test result
    await fireEvent.click(pan1SaveBtn);
    await waitFor(() => {
      expect(within(pan1Form).queryByText('UID: 25729')).toBeNull();
      expect(pan1SaveBtn.disabled).toBe(true);
      expect(pan1TestBtn.disabled).toBe(false);
    });

    // 2. Switch to library group and test TMDB + OpenAI
    await fireEvent.click(screen.getByRole('tab', { name: /媒体库与识别/ }));
    expect(window.location.search).toBe('?section=library');

    const tmdbForm = screen.getByRole('form', { name: 'TMDB 元数据' });
    await fireEvent.click(within(tmdbForm).getByRole('button', { name: '测试连接' }));
    await within(tmdbForm).findByText('配置未完成');
    await within(tmdbForm).findByText('invalid parameter: 未配置 TMDB API Key');

    const openaiForm = screen.getByRole('form', { name: 'OpenAI 标题解析' });
    await fireEvent.click(within(openaiForm).getByRole('button', { name: '测试连接' }));
    await within(openaiForm).findByText('模型: gpt-4o-mini');
    await within(openaiForm).findByText('模型在列');

    // 3. Switch to messaging group and test Telegram
    await fireEvent.click(screen.getByRole('tab', { name: /消息与推送/ }));
    expect(window.location.search).toBe('?section=messaging');

    const telegramForm = screen.getByRole('form', { name: 'Telegram 机器人' });
    await fireEvent.click(within(telegramForm).getByRole('button', { name: '测试连接' }));
    await within(telegramForm).findByText('@demo_bot');
    await within(telegramForm).findByText('Bot ID: 99');

    // 4. Switch to playback group and test Emby
    await fireEvent.click(screen.getByRole('tab', { name: /Emby 与本地服务/ }));
    expect(window.location.search).toBe('?section=playback');

    const embyForm = screen.getByRole('form', { name: 'Emby 增量通知' });
    await fireEvent.click(within(embyForm).getByRole('button', { name: '测试连接' }));
    await within(embyForm).findByText('鉴权失败');
    await within(embyForm).findByText('unauthorized: Emby 认证失败或凭据无效 (401/403)');
  });

  test('readiness bar navigation, pending restart notice, non-blocking group switching, and dirty refresh confirm', async () => {
    let configFetchCount = 0;

    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') {
        configFetchCount += 1;
        return jsonResponse(
          makeConfigResponse({
            pending_restart_sections: ['media_server'],
          }),
        );
      }
      if (url === '/api/drives/pan123-main/auth') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          last_check: null,
        } satisfies Pan123AuthStatus);
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const readiness = await screen.findByRole('region', { name: '系统链路就绪状态' });

    // Readiness bar shows core items + optional Telegram + pending restart notice
    expect(within(readiness).getByText('2/3')).toBeTruthy();
    expect(within(readiness).getByText('已授权')).toBeTruthy();
    expect(within(readiness).getByText('未启用')).toBeTruthy();
    const restartBanner = await screen.findByRole('status');
    expect(restartBanner.textContent).toContain('需重启 BigBrother 服务后生效：Media Server');

    // Edit pan115 without saving, switch group via readiness node, then switch back — draft persists
    const pan115Form = screen.getByRole('form', { name: '115 分享解析' });
    const intervalInput = within(pan115Form).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    await fireEvent.input(intervalInput, { target: { value: '2500' } });

    await fireEvent.click(within(readiness).getByRole('button', { name: /TMDB/ }));
    await screen.findByRole('form', { name: 'TMDB 元数据' });

    // Refresh while dirty opens inline confirmation instead of immediately reloading
    await fireEvent.click(screen.getByRole('button', { name: '刷新配置' }));
    const confirmBox = await screen.findByRole('alert');
    expect(confirmBox.textContent).toContain('有未保存更改，刷新将覆盖当前草稿');
    expect(configFetchCount).toBe(1);

    await fireEvent.click(within(confirmBox).getByRole('button', { name: '取消' }));
    await fireEvent.click(screen.getByRole('tab', { name: /网盘与来源/ }));
    const restoredIntervalInput = within(
      await screen.findByRole('form', { name: '115 分享解析' }),
    ).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    expect(restoredIntervalInput.value).toBe('2500');

    // Confirming refresh reloads config and resets dirty draft
    await fireEvent.click(screen.getByRole('button', { name: '刷新配置' }));
    await fireEvent.click(screen.getByRole('button', { name: '确认刷新' }));
    await waitFor(() => {
      expect(configFetchCount).toBe(2);
      const idleBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
      expect(idleBtn.disabled).toBe(false);
    });
    const resetIntervalInput = within(
      await screen.findByRole('form', { name: '115 分享解析' }),
    ).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    expect(resetIntervalInput.value).toBe('1500');
  });
});

describe('SettingsPage refresh concurrency locking', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
    window.history.replaceState(null, '', '/settings');
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    window.history.replaceState(null, '', '/settings');
  });

  test('disables editing across groups, inputs, secret fields, toggles, fieldsets, and action buttons while manual refresh is pending, blocks synthetic submit during refresh, and re-enables with fresh values when resolved', async () => {
    let configFetchCount = 0;
    let putCallCount = 0;
    let resolveSecondConfig: ((value: Response) => void) | undefined;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        configFetchCount += 1;
        if (configFetchCount === 1) {
          return jsonResponse(makeConfigResponse());
        }
        return await new Promise<Response>((resolve) => {
          resolveSecondConfig = resolve;
        });
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          last_check: null,
        } satisfies Pan123AuthStatus);
      }
      if (method === 'PUT') {
        putCallCount += 1;
        return jsonResponse(makeConfigResponse());
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const pan115Form = await screen.findByRole('form', { name: '115 分享解析' });

    const refreshBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
    await fireEvent.click(refreshBtn);

    await waitFor(() => {
      const busyRefreshBtn = screen.getByRole('button', { name: '刷新中...' }) as HTMLButtonElement;
      expect(busyRefreshBtn.disabled).toBe(true);
    });

    const pan123Form = screen.getByRole('form', { name: '123 云盘凭据' });
    const pan123Fieldset = pan123Form.querySelector('fieldset') as HTMLFieldSetElement;
    expect(pan123Fieldset.disabled).toBe(true);
    expect((within(pan123Form).getByLabelText('账号') as HTMLInputElement).disabled).toBe(true);
    expect((within(pan123Form).getByLabelText('密码') as HTMLInputElement).disabled).toBe(true);
    expect(
      (within(pan123Form).getByRole('button', { name: '清除' }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(pan123Form).getByLabelText('鉴权服务地址') as HTMLInputElement).disabled,
    ).toBe(true);
    expect(
      (within(pan123Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement).disabled,
    ).toBe(true);

    const driveAuthCard = screen.getByRole('article', { name: '123 云盘授权状态' });
    expect(
      (within(driveAuthCard).getByRole('button', { name: '测试连接' }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (within(driveAuthCard).getByRole('button', { name: '重新授权' }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (within(driveAuthCard).getByRole('button', { name: '清除令牌缓存' }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    const pan1Form = screen.getByRole('form', { name: '123 分享社区' });
    expect((within(pan1Form).getByLabelText('社区地址') as HTMLInputElement).disabled).toBe(true);
    expect((within(pan1Form).getByLabelText('会话 Cookie') as HTMLInputElement).disabled).toBe(
      true,
    );
    expect((within(pan1Form).getByLabelText('自动回复文案') as HTMLInputElement).disabled).toBe(
      true,
    );
    expect(
      (within(pan1Form).getByRole('button', { name: '测试连接' }) as HTMLButtonElement).disabled,
    ).toBe(true);

    const pan115Fieldset = pan115Form.querySelector('fieldset') as HTMLFieldSetElement;
    const intervalInput = within(pan115Form).getByLabelText(
      '请求最小间隔（毫秒）',
    ) as HTMLInputElement;
    expect(pan115Fieldset.disabled).toBe(true);
    expect(intervalInput.disabled).toBe(true);

    await fireEvent.submit(pan115Form);
    expect(putCallCount).toBe(0);

    // Switching tabs while refresh is still pending keeps target group locked
    await fireEvent.click(screen.getByRole('tab', { name: /Emby 与本地服务/ }));
    const embyForm = await screen.findByRole('form', { name: 'Emby 增量通知' });
    const embyEnableCheckbox = within(embyForm).getByLabelText('启用增量通知') as HTMLInputElement;
    expect(embyEnableCheckbox.disabled).toBe(true);
    expect((within(embyForm).getByLabelText('服务地址') as HTMLInputElement).disabled).toBe(true);
    expect((within(embyForm).getByLabelText('Emby API Key') as HTMLInputElement).disabled).toBe(
      true,
    );
    expect(
      (within(embyForm).getByRole('button', { name: '测试连接' }) as HTMLButtonElement).disabled,
    ).toBe(true);

    const freshConfig = makeConfigResponse();
    freshConfig.sections.pan115.request_interval_ms = 2200;
    freshConfig.sections.emby.enable = true;
    resolveSecondConfig!(jsonResponse(freshConfig));

    await waitFor(() => {
      const idleRefreshBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
      expect(idleRefreshBtn.disabled).toBe(false);
    });

    expect(embyEnableCheckbox.disabled).toBe(false);
    expect(embyEnableCheckbox.checked).toBe(true);

    await fireEvent.click(screen.getByRole('tab', { name: /网盘与来源/ }));
    const refreshedIntervalInput = within(
      await screen.findByRole('form', { name: '115 分享解析' }),
    ).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    expect(refreshedIntervalInput.disabled).toBe(false);
    expect(refreshedIntervalInput.value).toBe('2200');
  });

  test('disables editing during dirty-confirmed refresh and disables refresh while a save is in flight', async () => {
    let configFetchCount = 0;
    let resolveSecondConfig: ((value: Response) => void) | undefined;
    let resolvePutPan115: ((value: Response) => void) | undefined;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        configFetchCount += 1;
        if (configFetchCount === 1) {
          return jsonResponse(makeConfigResponse());
        }
        return await new Promise<Response>((resolve) => {
          resolveSecondConfig = resolve;
        });
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          last_check: null,
        } satisfies Pan123AuthStatus);
      }
      if (url === '/api/config/pan115' && method === 'PUT') {
        return await new Promise<Response>((resolve) => {
          resolvePutPan115 = resolve;
        });
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const pan115Form = await screen.findByRole('form', { name: '115 分享解析' });
    const intervalInput = within(pan115Form).getByLabelText(
      '请求最小间隔（毫秒）',
    ) as HTMLInputElement;

    await fireEvent.input(intervalInput, { target: { value: '2500' } });
    await fireEvent.click(screen.getByRole('button', { name: '刷新配置' }));
    await fireEvent.click(await screen.findByRole('button', { name: '确认刷新' }));

    await waitFor(() => {
      expect(intervalInput.disabled).toBe(true);
      expect(
        (screen.getByRole('button', { name: '刷新中...' }) as HTMLButtonElement).disabled,
      ).toBe(true);
    });

    resolveSecondConfig!(jsonResponse(makeConfigResponse()));

    await waitFor(() => {
      expect(
        (screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement).disabled,
      ).toBe(false);
    });
    expect(intervalInput.disabled).toBe(false);
    expect(intervalInput.value).toBe('1500');

    // Editing and saving disables refresh while PUT is in flight
    await fireEvent.input(intervalInput, { target: { value: '3000' } });
    const saveBtn = within(pan115Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement;
    await fireEvent.click(saveBtn);

    const refreshBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
    await waitFor(() => {
      expect(within(pan115Form).getByRole('button', { name: '保存中...' })).toBeTruthy();
      expect(refreshBtn.disabled).toBe(true);
    });

    await fireEvent.click(refreshBtn);
    expect(configFetchCount).toBe(2);

    const savedConfig = makeConfigResponse();
    savedConfig.sections.pan115.request_interval_ms = 3000;
    resolvePutPan115!(jsonResponse(savedConfig));

    await waitFor(() => {
      expect(refreshBtn.disabled).toBe(false);
      expect(saveBtn.disabled).toBe(true);
    });
    expect(intervalInput.value).toBe('3000');
  });
});
