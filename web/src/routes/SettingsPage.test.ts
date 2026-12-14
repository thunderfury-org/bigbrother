// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type { ConfigResponse, IntegrationCheckResult, Pan123AuthStatus } from '../lib/api';
import SettingsPage from './SettingsPage.svelte';

function makeConfigResponse(): ConfigResponse {
  const unconfiguredSecret = { configured: false, preview: null };
  return {
    config_path: '/tmp/data/config/config.yaml',
    pending_restart_sections: [],
    readonly_sections: ['console'],
    sections: {
      pan123: {
        username: '13800000000',
        password: { configured: true, preview: 'pw***12' },
        auth_server_base_url: 'https://api.oplist.org',
      },
      pan115: { request_interval_ms: 1500 },
      pan1: { base_url: 'https://123panfx.com', cookie: unconfiguredSecret, reply_message: '' },
      tmdb: { api_key: unconfiguredSecret },
      openai: { api_key: unconfiguredSecret, base_url: '', model: '' },
      telegram: { bot_token: unconfiguredSecret, user_id: 0, api_url: null },
      library: { remote_path: '/Media', local_path: '/tmp/media' },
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
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  test('renders attention banner only when unauthorized or expired, not when unconfigured', async () => {
    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeConfigResponse());
      if (url === '/api/drive/pan123/auth') {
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
    await screen.findByText('123 云盘授权状态（Drive Authorization）');
    expect(screen.queryByRole('status')).toBeNull();
    first.unmount();

    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeConfigResponse());
      if (url === '/api/drive/pan123/auth') {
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
    expect(banner.textContent).toContain('123 云盘（Library Drive）访问令牌已过期');
  });

  test('handles test connection success, disabled pending state, single failure rendering, and config save refresh', async () => {
    let authState: Pan123AuthStatus = {
      credentials_configured: true,
      status: 'unauthorized',
      expires_at: null,
      has_refresh_token: false,
      last_check: null,
    };
    let resolveTest: ((value: Response) => void) | undefined;
    let authFetchCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/config/pan123' && method === 'PUT') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/drive/pan123/auth' && method === 'GET') {
        authFetchCount += 1;
        return jsonResponse(authState);
      }
      if (url === '/api/drive/pan123/auth/test' && method === 'POST') {
        return await new Promise<Response>((resolve) => {
          resolveTest = resolve;
        });
      }
      if (url === '/api/drive/pan123/auth/reauthorize' && method === 'POST') {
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
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await screen.findByText('123 云盘授权状态（Drive Authorization）');
    expect((await screen.findByRole('status')).textContent).toContain(
      '123 云盘（Library Drive）尚未完成授权',
    );
    expect(authFetchCount).toBe(1);

    const driveAuthCard = screen.getByRole('article', { name: '123 云盘授权状态' });
    const testBtn = within(driveAuthCard).getByRole('button', {
      name: '测试连接',
    }) as HTMLButtonElement;
    const reauthBtn = within(driveAuthCard).getByRole('button', {
      name: '重新授权',
    }) as HTMLButtonElement;
    const clearBtn = within(driveAuthCard).getByRole('button', {
      name: '清除令牌缓存',
    }) as HTMLButtonElement;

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
    expect(screen.getByText('已持有')).toBeTruthy();

    // Failed reauthorize surfaces error once in check box without duplicate alert banner
    await fireEvent.click(reauthBtn);
    const errNodes = await screen.findAllByText('unauthorized: bad password');
    expect(errNodes).toHaveLength(1);
    expect(screen.queryByRole('alert')).toBeNull();

    // Saving Pan123 config refreshes drive auth status automatically
    const saveBtn = screen.getByRole('button', { name: '保存 Pan123 配置' });
    await fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(authFetchCount).toBe(2);
    });
  });
});

describe('SettingsPage integration connectivity UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  test('tests all 5 integrations with pending lock, result chips, failure feedback, and save reset', async () => {
    let resolvePan1Test: ((value: Response) => void) | undefined;
    let pan1CallCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/config/pan1' && method === 'PUT') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/drive/pan123/auth' && method === 'GET') {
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
    await screen.findByText('123 分享社区（Community Source）');

    // 1. Pan1 card test with loading state preventing duplicate clicks, then save clears stale result
    const pan1Form = screen.getByRole('form', { name: '123 分享社区' });
    const pan1TestBtn = within(pan1Form).getByRole('button', {
      name: '测试连接',
    }) as HTMLButtonElement;
    await fireEvent.click(pan1TestBtn);
    await waitFor(() => {
      expect(pan1TestBtn.disabled).toBe(true);
    });
    await fireEvent.click(pan1TestBtn);
    expect(pan1CallCount).toBe(1);
    await within(pan1Form).findByText('正在测试当前已保存配置的连通性...');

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

    await fireEvent.click(within(pan1Form).getByRole('button', { name: '保存社区配置' }));
    await waitFor(() => {
      expect(within(pan1Form).queryByText('UID: 25729')).toBeNull();
    });

    // 2. Switch to metadata tab and test TMDB, OpenAI, Telegram, and Emby cards
    await fireEvent.click(screen.getByRole('tab', { name: '元数据与通知' }));

    const tmdbForm = screen.getByRole('form', { name: 'TMDB 元数据' });
    await fireEvent.click(within(tmdbForm).getByRole('button', { name: '测试连接' }));
    await within(tmdbForm).findByText('配置未完成');
    await within(tmdbForm).findByText('invalid parameter: 未配置 TMDB API Key');

    const openaiForm = screen.getByRole('form', { name: 'OpenAI 标题解析' });
    await fireEvent.click(within(openaiForm).getByRole('button', { name: '测试连接' }));
    await within(openaiForm).findByText('模型: gpt-4o-mini');
    await within(openaiForm).findByText('模型在列');

    const telegramForm = screen.getByRole('form', { name: 'Telegram 机器人' });
    await fireEvent.click(within(telegramForm).getByRole('button', { name: '测试连接' }));
    await within(telegramForm).findByText('@demo_bot');
    await within(telegramForm).findByText('Bot ID: 99');

    const embyForm = screen.getByRole('form', { name: 'Emby 增量通知' });
    await fireEvent.click(within(embyForm).getByRole('button', { name: '测试连接' }));
    await within(embyForm).findByText('鉴权失败');
    await within(embyForm).findByText('unauthorized: Emby 认证失败或凭据无效 (401/403)');
  });
});
