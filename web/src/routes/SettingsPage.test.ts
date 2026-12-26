// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type { ConfigResponse, DriveAuthStatus, IntegrationCheckResult } from '../lib/api';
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
      sources: {
        telegram: { enabled: false, bot_token: unconfiguredSecret, user_id: 0, api_url: null },
        sites: [
          {
            id: 'pan1-main',
            name: '123 分享社区',
            provider: 'pan1',
            enabled: true,
            base_url: 'https://123panfx.com',
            cookie: unconfiguredSecret,
            reply_message: '',
          },
        ],
        parsers: {
          pan115: { request_interval_ms: 1500 },
        },
      },
      notifications: [
        {
          id: 'tg-main',
          name: 'Telegram 通知',
          provider: 'telegram',
          enabled: false,
          use_source_bot: true,
          bot_token: unconfiguredSecret,
          chat_id: 0,
          api_url: null,
        },
      ],
      metadata: {
        tmdb: { api_key: unconfiguredSecret },
        llm: { api_key: unconfiguredSecret, base_url: '', model: '' },
      },
      media: {
        local_path: '/tmp/media',
        server: {
          host: '127.0.0.1',
          port: 3100,
          advertise_base_url: null,
          effective_advertise_base_url: 'http://127.0.0.1:3100',
          strm_path_prefix: '/d',
        },
        emby: {
          server_url: null,
          api_key: unconfiguredSecret,
          notify: {
            enable: false,
            path_mapping: { local_prefix: '', emby_prefix: '' },
          },
          proxy: {
            enable: false,
            host: '127.0.0.1',
            port: 8097,
          },
          webhook: {
            enable: false,
            token: unconfiguredSecret,
          },
        },
      },
      console: { enable: true, host: '127.0.0.1', port: 3200, readonly: true },
    },
  };
  return { ...base, ...overrides };
}

function makeMultiDriveConfigResponse(): ConfigResponse {
  const base = makeConfigResponse();
  base.sections.drives = [
    {
      id: 'pan123-main',
      name: '主 123 网盘',
      provider: 'pan123',
      enabled: true,
      priority: 200,
      remote_path: '/Media',
      username: '13800000000',
      password: { configured: true, preview: null },
      auth_server_base_url: 'https://api.oplist.org',
    },
    {
      id: 'pan115-backup',
      name: '115 备份库',
      provider: 'pan115',
      enabled: true,
      priority: 100,
      remote_path: '/Video115',
      client_id: 'cid-115',
      refresh_token: { configured: true, preview: 'rt-1...9999' },
      cookie: { configured: false, preview: null },
    },
    {
      id: 'quark-extra',
      name: '夸克盘',
      provider: 'quark',
      enabled: true,
      priority: 50,
      remote_path: '/Quark',
      cookie: { configured: true, preview: 'qk...1234' },
      refresh_token: { configured: false, preview: null },
      device_id: '',
      tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
    },
  ];
  return base;
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('SettingsPage multi-drive management & per-drive auth UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
    window.history.replaceState(null, '', '/settings');
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    window.history.replaceState(null, '', '/settings');
  });

  test('renders attention alert only when unauthorized or expired, not when unconfigured or unsupported', async () => {
    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeMultiDriveConfigResponse());
      if (url === '/api/drives/pan123-main/auth') {
        const status: DriveAuthStatus = {
          credentials_configured: false,
          status: 'unconfigured',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        };
        return jsonResponse(status);
      }
      if (url === '/api/drives/pan115-backup/auth') {
        const status: DriveAuthStatus = {
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        };
        return jsonResponse(status);
      }
      if (url === '/api/drives/quark-extra/auth') {
        return new Response('does not support OAuth auth session', { status: 400 });
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    const first = render(SettingsPage);
    await screen.findByTestId('drives-card-grid');
    expect(screen.queryByRole('navigation', { name: '网盘列表' })).toBeNull();
    expect(screen.getByTestId('drive-card-pan123-main')).toBeTruthy();
    expect(screen.getByTestId('drive-card-pan115-backup')).toBeTruthy();
    expect(screen.getByTestId('drive-card-quark-extra')).toBeTruthy();
    expect(screen.queryByRole('status')).toBeNull();
    first.unmount();

    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') return jsonResponse(makeMultiDriveConfigResponse());
      if (url === '/api/drives/pan123-main/auth') {
        const status: DriveAuthStatus = {
          credentials_configured: true,
          status: 'expired',
          expires_at: '2026-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        };
        return jsonResponse(status);
      }
      if (url === '/api/drives/pan115-backup/auth') {
        const status: DriveAuthStatus = {
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: true,
          last_check: null,
        };
        return jsonResponse(status);
      }
      if (url === '/api/drives/quark-extra/auth') {
        return new Response('does not support OAuth auth session', { status: 400 });
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const banner = await screen.findByRole('status');
    expect(banner.textContent).toContain('1 个网盘访问令牌已过期：主 123 网盘');
    await fireEvent.click(within(banner).getByRole('button', { name: '前往处理' }));
    const dialog = await screen.findByRole('dialog');
    await within(dialog).findByRole('article', { name: '主 123 网盘 授权状态' });
    expect(window.location.search).toBe('?drive=pan123-main');
  });

  test('supports creating pan115 and quark drives, reordering drives, and deleting with confirmation', async () => {
    let currentConfig = makeConfigResponse();
    const createPayloads: unknown[] = [];
    const reorderPayloads: unknown[] = [];
    const deletedIds: string[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(currentConfig);
      }
      if (url === '/api/drives' && method === 'POST') {
        const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
        createPayloads.push(payload);
        if (payload.provider === 'pan115') {
          currentConfig = {
            ...currentConfig,
            sections: {
              ...currentConfig.sections,
              drives: [
                ...currentConfig.sections.drives,
                {
                  id: String(payload.id),
                  name: String(payload.name),
                  provider: 'pan115',
                  enabled: Boolean(payload.enabled),
                  priority: Number(payload.priority),
                  remote_path: String(payload.remote_path),
                  client_id: String(payload.client_id ?? ''),
                  refresh_token: { configured: true, preview: 'rt-1...abcd' },
                  cookie: { configured: Boolean(payload.cookie && (payload.cookie as { action?: string }).action === 'set'), preview: null },
                },
              ],
            },
          };
          return jsonResponse(currentConfig, 201);
        }
        if (payload.provider === 'quark') {
          currentConfig = {
            ...currentConfig,
            sections: {
              ...currentConfig.sections,
              drives: [
                ...currentConfig.sections.drives,
                {
                  id: String(payload.id),
                  name: String(payload.name),
                  provider: 'quark',
                  enabled: Boolean(payload.enabled),
                  priority: Number(payload.priority),
                  remote_path: String(payload.remote_path),
                  cookie: { configured: true, preview: 'ck-q...wxyz' },
                  refresh_token: { configured: false, preview: null },
                  device_id: String(payload.device_id ?? ''),
                  tv_auth_server_base_url: String(
                    payload.tv_auth_server_base_url ?? 'http://api.extscreen.com/quarkdrive',
                  ),
                },
              ],
            },
          };
          return jsonResponse(currentConfig, 201);
        }
      }
      if (url === '/api/drives/reorder' && method === 'PUT') {
        const body = JSON.parse(String(init?.body)) as { drive_ids: string[] };
        reorderPayloads.push(body);
        const byId = new Map(currentConfig.sections.drives.map((d) => [d.id, d]));
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            drives: body.drive_ids.map((id, idx) => ({
              ...byId.get(id)!,
              priority: (body.drive_ids.length - idx) * 100,
            })),
          },
        };
        return jsonResponse(currentConfig);
      }
      if (url.startsWith('/api/drives/') && url.endsWith('/auth') && method === 'GET') {
        if (url.includes('pan123-main')) {
          return jsonResponse({
            credentials_configured: true,
            status: 'authorized',
            expires_at: '2027-01-01T00:00:00Z',
            has_refresh_token: true,
            has_cookie: false,
            last_check: null,
          } satisfies DriveAuthStatus);
        }
        if (url.includes('pan115-main')) {
          return jsonResponse({
            credentials_configured: true,
            status: 'authorized',
            expires_at: '2027-01-01T00:00:00Z',
            has_refresh_token: true,
            has_cookie: false,
            last_check: null,
          } satisfies DriveAuthStatus);
        }
        return new Response('does not support OAuth auth session', { status: 400 });
      }
      if (url === '/api/drives/quark-main' && method === 'DELETE') {
        deletedIds.push('quark-main');
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            drives: currentConfig.sections.drives.filter((d) => d.id !== 'quark-main'),
          },
        };
        return jsonResponse(currentConfig);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await screen.findByTestId('drives-card-grid');
    expect(screen.queryByRole('navigation', { name: '网盘列表' })).toBeNull();

    // Create a Pan115 drive via modal trigger
    await fireEvent.click(screen.getByRole('button', { name: '添加网盘' }));
    const createDialog = await screen.findByRole('dialog');
    const createForm = within(createDialog).getByRole('form', { name: '添加网盘' });
    const providerSelect = within(createForm).getByLabelText('网盘类型') as HTMLSelectElement;
    await fireEvent.change(providerSelect, { target: { value: 'pan115' } });

    // Pan115 direct QR & manual guidance and fields should appear (no OpenList wording)
    expect(createForm.textContent).toContain('扫码授权');
    expect(createForm.textContent).not.toContain('OpenList');
    expect((within(createForm).getByLabelText('网盘 ID') as HTMLInputElement).value).toBe('pan115-main');
    await fireEvent.input(within(createForm).getByLabelText('远端目录路径'), {
      target: { value: '/Video115' },
    });
    await fireEvent.input(within(createForm).getByLabelText('Client ID'), {
      target: { value: 'cid-test' },
    });
    await fireEvent.input(within(createForm).getByLabelText('Cookie'), {
      target: { value: 'UID=u1; CID=c1; SEID=s1' },
    });
    await fireEvent.input(within(createForm).getByLabelText('Refresh Token'), {
      target: { value: 'rt-secret-token' },
    });
    await fireEvent.click(within(createForm).getByRole('button', { name: '创建网盘' }));

    // Auto-closes modal after creating Pan115 drive and shows its card in the list
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await screen.findByTestId('drive-card-pan115-main');
    expect(createPayloads[0]).toEqual({
      id: 'pan115-main',
      name: '115 网盘',
      provider: 'pan115',
      enabled: true,
      priority: 90,
      remote_path: '/Video115',
      client_id: 'cid-test',
      refresh_token: { action: 'set', value: 'rt-secret-token' },
      cookie: { action: 'set', value: 'UID=u1; CID=c1; SEID=s1' },
    });

    // Create a Quark drive
    await fireEvent.click(screen.getByRole('button', { name: '添加网盘' }));
    const quarkDialog = await screen.findByRole('dialog');
    const quarkCreateForm = within(quarkDialog).getByRole('form', { name: '添加网盘' });
    await fireEvent.change(within(quarkCreateForm).getByLabelText('网盘类型'), {
      target: { value: 'quark' },
    });
    await fireEvent.input(within(quarkCreateForm).getByLabelText('远端目录路径'), {
      target: { value: '/Quark' },
    });
    await fireEvent.input(within(quarkCreateForm).getByLabelText('网页 Cookie'), {
      target: { value: 'cookie-abc' },
    });
    await fireEvent.click(within(quarkCreateForm).getByRole('button', { name: '创建网盘' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await screen.findByTestId('drive-card-quark-main');
    expect(createPayloads[1]).toEqual({
      id: 'quark-main',
      name: '夸克网盘',
      provider: 'quark',
      enabled: true,
      priority: 80,
      remote_path: '/Quark',
      cookie: { action: 'set', value: 'cookie-abc' },
      refresh_token: { action: 'keep' },
      device_id: '',
      tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
    });

    // Reorder pan115-main up (from index 1 to index 0) directly on card
    const pan115Card = await screen.findByTestId('drive-card-pan115-main');
    await fireEvent.click(within(pan115Card).getByRole('button', { name: '上移 115 网盘' }));
    await waitFor(() => {
      expect(reorderPayloads).toEqual([{ drive_ids: ['pan115-main', 'pan123-main', 'quark-main'] }]);
    });

    // Delete quark-main from card opens confirmation dialog
    const quarkCard = screen.getByTestId('drive-card-quark-main');
    await fireEvent.click(within(quarkCard).getByRole('button', { name: '删除 夸克网盘' }));
    expect(deletedIds).toEqual([]);
    const deleteDialog = await screen.findByRole('alertdialog');
    await fireEvent.click(within(deleteDialog).getByRole('button', { name: '确认删除' }));
    await waitFor(() => {
      expect(deletedIds).toEqual(['quark-main']);
      expect(screen.queryByTestId('drive-card-quark-main')).toBeNull();
    });
  });

  test('handles per-drive auth test/reauthorize/clear, independent dirty isolation, and drive credential save', async () => {
    let authState: DriveAuthStatus = {
      credentials_configured: true,
      status: 'unauthorized',
      expires_at: null,
      has_refresh_token: false,
      has_cookie: false,
      last_check: null,
    };
    let resolveTest: ((value: Response) => void) | undefined;
    let authFetchCount = 0;
    let clearCallCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeMultiDriveConfigResponse());
      }
      if (url === '/api/drives/pan123-main' && method === 'PUT') {
        const updated = makeMultiDriveConfigResponse();
        if (updated.sections.drives[0].provider === 'pan123') {
          updated.sections.drives[0].username = '13900000000';
        }
        return jsonResponse(updated);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        authFetchCount += 1;
        return jsonResponse(authState);
      }
      if (url === '/api/drives/pan115-backup/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/drives/quark-extra/auth' && method === 'GET') {
        return new Response('does not support OAuth auth session', { status: 400 });
      }
      if (url === '/api/drives/pan123-main/auth/test' && method === 'POST') {
        return await new Promise<Response>((resolve) => {
          resolveTest = resolve;
        });
      }
      if (url === '/api/drives/pan123-main/auth/reauthorize' && method === 'POST') {
        const failStatus: DriveAuthStatus = {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: false,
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
          has_cookie: false,
          last_check: null,
        };
        return jsonResponse(authState);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await screen.findByTestId('drives-card-grid');
    expect((await screen.findByRole('status')).textContent).toContain('1 个网盘尚未完成授权：主 123 网盘');
    expect(authFetchCount).toBe(1);

    const pan123Card = screen.getByTestId('drive-card-pan123-main');
    await fireEvent.click(within(pan123Card).getByRole('button', { name: '编辑与授权 主 123 网盘' }));
    const pan123Modal = await screen.findByRole('dialog');
    const driveAuthCard = within(pan123Modal).getByRole('article', { name: '主 123 网盘 授权状态' });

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
      has_cookie: false,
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

    await within(driveAuthCard).findByText('OpenAPI 连接正常，根目录共 4 个条目');
    expect(screen.queryByRole('status')).toBeNull();
    expect(within(driveAuthCard).getByText('已持有')).toBeTruthy();

    // Failed reauthorize surfaces error once in check box without duplicate alert banner
    await fireEvent.click(reauthBtn);
    const errNodes = await within(driveAuthCard).findAllByText('unauthorized: bad password');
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

    // Editing Pan123 locks Pan123's auth buttons until saved
    const pan123Form = within(pan123Modal).getByRole('form', { name: '主 123 网盘 凭据' });
    const saveBtn = within(pan123Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);

    await fireEvent.click(within(pan123Form).getByRole('button', { name: '修改凭据' }));
    const usernameInput = within(pan123Form).getByLabelText('账号') as HTMLInputElement;
    await fireEvent.input(usernameInput, { target: { value: '13900000000' } });
    expect(saveBtn.disabled).toBe(false);
    expect(testBtn.disabled).toBe(true);
    expect(within(driveAuthCard).getByText('凭据有未保存更改，请先保存后再测试或重新授权')).toBeTruthy();

    await fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(authFetchCount).toBe(2);
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    // Opening Pan115 modal & closing while dirty triggers inline discard confirmation
    const pan115Card = screen.getByTestId('drive-card-pan115-backup');
    await fireEvent.click(within(pan115Card).getByRole('button', { name: '编辑与授权 115 备份库' }));
    const pan115Modal = await screen.findByRole('dialog');
    const pan115Form = within(pan115Modal).getByRole('form', { name: '115 备份库 凭据' });
    expect(within(pan115Form).queryByLabelText('Client ID')).toBeNull();
    await fireEvent.click(within(pan115Form).getByRole('button', { name: '修改凭据' }));
    await fireEvent.input(within(pan115Form).getByLabelText('Client ID'), {
      target: { value: 'cid-edited' },
    });

    await fireEvent.click(within(pan115Modal).getByRole('button', { name: '关闭' }));
    const discardAlert = await within(pan115Modal).findByRole('alert');
    expect(discardAlert.textContent).toContain('确定放弃修改并关闭弹框');
    await fireEvent.click(within(discardAlert).getByRole('button', { name: '继续编辑' }));
    expect((within(pan115Form).getByLabelText('Client ID') as HTMLInputElement).value).toBe(
      'cid-edited',
    );

    await fireEvent.click(within(pan115Modal).getByRole('button', { name: '关闭' }));
    const discardAlert2 = await within(pan115Modal).findByRole('alert');
    await fireEvent.click(within(discardAlert2).getByRole('button', { name: '放弃并关闭' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  test('supports pan115 cookie status telemetry, hybrid QR flow with fallback transition, openapi_only toggle, and timer cleanup', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const startRequests: boolean[] = [];
      let pollCount = 0;

      globalThis.fetch = vi.fn(async (input, init) => {
        const url = String(input);
        const method = init?.method ?? 'GET';

        if (url === '/api/config' && method === 'GET') {
          const cfg = makeMultiDriveConfigResponse();
          cfg.sections.drives = [cfg.sections.drives[1]];
          return jsonResponse(cfg);
        }
        if (url === '/api/drives/pan115-backup/auth' && method === 'GET') {
          return jsonResponse({
            credentials_configured: false,
            status: 'unconfigured',
            expires_at: null,
            has_refresh_token: false,
            has_cookie: false,
            last_check: null,
          } satisfies DriveAuthStatus);
        }
        if (url === '/api/drives/pan115-backup/auth/qrcode' && method === 'POST') {
          const body = JSON.parse(String(init?.body)) as { openapi_only: boolean };
          startRequests.push(body.openapi_only);
          pollCount = 0;
          return jsonResponse({
            session_id: `sess-${startRequests.length}`,
            mode: body.openapi_only ? 'openapi_only' : 'hybrid',
            qrcode_url: 'https://115.com/qr/1',
            qrcode_svg: `<svg data-testid="qr-svg-${startRequests.length}"></svg>`,
            expires_in: 300,
          });
        }
        if (url === '/api/drives/pan115-backup/auth/qrcode/sess-1' && method === 'GET') {
          pollCount += 1;
          if (pollCount === 1) {
            return jsonResponse({ status: 'scanned' });
          }
          if (pollCount === 2) {
            return jsonResponse({
              status: 'fallback_pkce',
              mode: 'openapi_only',
              qrcode_url: 'https://115.com/qr/pkce-2',
              qrcode_svg: '<svg data-testid="qr-svg-fallback"></svg>',
              error: 'auto confirm blocked',
              drive_auth: {
                credentials_configured: true,
                status: 'unauthorized',
                expires_at: null,
                has_refresh_token: false,
                has_cookie: true,
                last_check: null,
              } satisfies DriveAuthStatus,
            });
          }
          return jsonResponse({
            status: 'confirmed',
            mode: 'openapi_only',
            has_cookie: true,
            drive_auth: {
              credentials_configured: true,
              status: 'authorized',
              expires_at: '2027-01-01T00:00:00Z',
              has_refresh_token: true,
              has_cookie: true,
              last_check: null,
            } satisfies DriveAuthStatus,
          });
        }
        if (url === '/api/drives/pan115-backup/auth/qrcode/sess-2' && method === 'GET') {
          return jsonResponse({ status: 'waiting' });
        }
        throw new Error(`unexpected fetch: ${method} ${url}`);
      }) as typeof fetch;

      render(SettingsPage);
      const card = await screen.findByTestId('drive-card-pan115-backup');
      await fireEvent.click(within(card).getByRole('button', { name: '编辑与授权 115 备份库' }));
      const modal = await screen.findByRole('dialog');
      const authCard = within(modal).getByRole('article', { name: '115 备份库 授权状态' });
      const cookieDt = within(authCard).getByText('Cookie 状态');
      expect(cookieDt.parentElement?.textContent).toContain('未配置');

      await fireEvent.click(within(authCard).getByRole('button', { name: '扫码授权' }));
      const qrRegion = await within(authCard).findByRole('region', { name: '115 备份库 扫码授权' });
      expect(startRequests).toEqual([false]);
      expect(within(qrRegion).getByTestId('qr-svg-1')).toBeTruthy();

      // 1st poll -> scanned
      await vi.advanceTimersByTimeAsync(1500);
      await within(qrRegion).findByText(/手机已扫码/);

      // 2nd poll -> fallback_pkce seamlessly switches QR without exposing internal terms
      await vi.advanceTimersByTimeAsync(1500);
      await within(qrRegion).findByTestId('qr-svg-fallback');
      expect(qrRegion.textContent).toContain('再扫一次二维码完成开放平台授权');
      expect(qrRegion.textContent).not.toContain('fallback_pkce');
      expect(within(authCard).getByText('已就绪')).toBeTruthy();

      // 3rd poll -> confirmed
      await vi.advanceTimersByTimeAsync(1500);
      await within(qrRegion).findByText(/扫码授权完成/);
      expect(within(authCard).getAllByText('已授权').length).toBeGreaterThanOrEqual(1);

      // Toggling openapi_only starts new QR session and closing cancels polling
      const checkbox = within(qrRegion).getByRole('checkbox', {
        name: '仅获取 OpenAPI 授权（不保存 Cookie）',
      }) as HTMLInputElement;
      await fireEvent.click(checkbox);
      await waitFor(() => {
        expect(startRequests).toEqual([false, true]);
      });

      await fireEvent.click(within(qrRegion).getByRole('button', { name: '关闭扫码面板' }));
      const callsBeforeWait = (globalThis.fetch as ReturnType<typeof vi.fn>).mock.calls.length;
      await vi.advanceTimersByTimeAsync(4000);
      expect((globalThis.fetch as ReturnType<typeof vi.fn>).mock.calls.length).toBe(callsBeforeWait);
    } finally {
      vi.useRealTimers();
    }
  });

  test('Quark QR auth panel renders JPEG data URL image, hides 115-only toggle, and confirms status', async () => {
    vi.useFakeTimers();
    try {
      const cfg = makeMultiDriveConfigResponse();
      globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? 'GET';
        if (url === '/api/config' && method === 'GET') {
          return jsonResponse(cfg);
        }
        if (url.endsWith('/auth') && method === 'GET') {
          return jsonResponse({
            credentials_configured: true,
            status: 'unauthorized',
            expires_at: null,
            has_refresh_token: false,
            has_cookie: true,
            last_check: null,
          } satisfies DriveAuthStatus);
        }
        if (url === '/api/drives/quark-extra/auth/qrcode' && method === 'POST') {
          return jsonResponse({
            session_id: 'quark-qr-1',
            mode: 'openapi_only',
            qrcode_url: '',
            qrcode_svg: '',
            qrcode_image: 'data:image/jpeg;base64,QUJD',
            expires_in: 300,
          });
        }
        if (url === '/api/drives/quark-extra/auth/qrcode/quark-qr-1' && method === 'GET') {
          return jsonResponse({
            status: 'confirmed',
            mode: 'openapi_only',
            has_cookie: true,
            drive_auth: {
              credentials_configured: true,
              status: 'authorized',
              expires_at: '2027-01-01T00:00:00Z',
              has_refresh_token: true,
              has_cookie: true,
              last_check: null,
            } satisfies DriveAuthStatus,
          });
        }
        throw new Error(`unexpected fetch: ${method} ${url}`);
      }) as typeof fetch;

      render(SettingsPage);
      const card = await screen.findByTestId('drive-card-quark-extra');
      await fireEvent.click(within(card).getByRole('button', { name: '编辑与授权 夸克盘' }));
      const modal = await screen.findByRole('dialog');
      const authCard = within(modal).getByRole('article', { name: '夸克盘 授权状态' });

      await fireEvent.click(within(authCard).getByRole('button', { name: '扫码授权' }));
      const qrRegion = await within(authCard).findByRole('region', { name: '夸克盘 扫码授权' });

      // Hides Pan115-specific openapi_only checkbox
      expect(
        within(qrRegion).queryByRole('checkbox', {
          name: '仅获取 OpenAPI 授权（不保存 Cookie）',
        }),
      ).toBeNull();
      const img = within(qrRegion).getByRole('img', { name: '夸克 TV 授权二维码' }) as HTMLImageElement;
      expect(img.src).toBe('data:image/jpeg;base64,QUJD');

      await vi.advanceTimersByTimeAsync(1500);
      await within(qrRegion).findByText(/夸克 TV 扫码授权完成/);
      expect(within(authCard).getAllByText('已授权').length).toBeGreaterThanOrEqual(1);
    } finally {
      vi.useRealTimers();
    }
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

  test('tests builtin and scoped integrations with pending lock, dirty lock, save reset, and secret draft reveal', async () => {
    let resolveSiteTest: ((value: Response) => void) | undefined;
    let siteTestCallCount = 0;

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(makeConfigResponse());
      }
      if (url === '/api/sources/sites/pan1-main' && method === 'PUT') {
        const updated = makeConfigResponse();
        updated.sections.sources.sites[0].reply_message = '感谢分享';
        return jsonResponse(updated);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: false,
          status: 'unconfigured',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/sources/sites/pan1-main/test' && method === 'POST') {
        siteTestCallCount += 1;
        return await new Promise<Response>((resolve) => {
          resolveSiteTest = resolve;
        });
      }
      if (url === '/api/integrations/sources.telegram/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'sources.telegram',
          ok: true,
          checked_at: '2026-12-14T08:00:00Z',
          message: 'Telegram 消息源机器人连接正常（@demo_bot）',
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
      if (url === '/api/notifications/tg-main/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'notification:tg-main',
          ok: true,
          checked_at: '2026-12-14T08:00:00Z',
          message: 'Telegram 通知渠道连接正常（@notify_bot）',
          details: {
            kind: 'telegram',
            bot_id: 100,
            username: 'notify_bot',
            first_name: 'Notify',
          },
          error: null,
        };
        return jsonResponse(res);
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
      if (url === '/api/integrations/llm/test' && method === 'POST') {
        const res: IntegrationCheckResult = {
          target: 'llm',
          ok: true,
          checked_at: '2026-12-14T08:00:00Z',
          message: 'LLM 接口连接正常，模型「gpt-4o-mini」可用',
          details: {
            kind: 'llm',
            model: 'gpt-4o-mini',
            listed_models_count: 5,
            model_listed: true,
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
    await fireEvent.click(await screen.findByRole('tab', { name: /来源与解析/ }));
    expect(window.location.search).toBe('?section=sources');
    const pan1Form = await screen.findByRole('form', { name: '123 分享社区' });

    const pan1SaveBtn = within(pan1Form).getByRole('button', { name: '保存更改' }) as HTMLButtonElement;
    expect(pan1SaveBtn.disabled).toBe(true);
    expect(within(pan1Form).queryByRole('button', { name: '放弃修改' })).toBeNull();

    const pan1TestBtn = within(pan1Form).getByRole('button', {
      name: '测试连接',
    }) as HTMLButtonElement;
    await fireEvent.click(pan1TestBtn);
    await waitFor(() => {
      expect(pan1TestBtn.disabled).toBe(true);
    });
    await fireEvent.click(pan1TestBtn);
    expect(siteTestCallCount).toBe(1);
    await within(pan1Form).findByText('正在测试已保存配置的连通性…');

    resolveSiteTest!(
      jsonResponse({
        target: 'site:pan1-main',
        ok: true,
        checked_at: '2026-12-14T08:00:00Z',
        message: '123 分享社区连接正常，Cookie 已登录（uid=25729）',
        details: { kind: 'pan1', uid: 25729 },
        error: null,
      } satisfies IntegrationCheckResult),
    );
    await within(pan1Form).findByText('UID: 25729');
    expect(pan1TestBtn.disabled).toBe(false);

    const cookieInput = within(pan1Form).getByLabelText('会话 Cookie') as HTMLInputElement;
    expect(cookieInput.type).toBe('password');
    expect(within(pan1Form).queryByRole('button', { name: '显示输入内容' })).toBeNull();

    await fireEvent.input(cookieInput, { target: { value: 'bbs_sid=draft' } });
    const eyeBtn = within(pan1Form).getByRole('button', { name: '显示输入内容' });
    await fireEvent.click(eyeBtn);
    expect(cookieInput.type).toBe('text');
    await fireEvent.click(within(pan1Form).getByRole('button', { name: '隐藏输入内容' }));
    expect(cookieInput.type).toBe('password');

    await fireEvent.click(within(pan1Form).getByRole('button', { name: '放弃修改' }));
    expect(cookieInput.value).toBe('');
    expect(within(pan1Form).queryByRole('button', { name: '显示输入内容' })).toBeNull();

    const replyInput = within(pan1Form).getByLabelText('自动回复文案') as HTMLInputElement;
    await fireEvent.input(replyInput, { target: { value: '感谢分享' } });
    expect(pan1SaveBtn.disabled).toBe(false);
    expect(pan1TestBtn.disabled).toBe(true);
    expect(within(pan1Form).getByText('请先保存更改后再测试')).toBeTruthy();

    await fireEvent.click(pan1SaveBtn);
    await waitFor(() => {
      expect(within(pan1Form).queryByText('UID: 25729')).toBeNull();
      expect(pan1SaveBtn.disabled).toBe(true);
      expect(pan1TestBtn.disabled).toBe(false);
    });

    const telegramForm = screen.getByRole('form', { name: 'Telegram 消息源' });
    await fireEvent.click(within(telegramForm).getByRole('button', { name: '测试连接' }));
    await within(telegramForm).findByText('@demo_bot');
    await within(telegramForm).findByText('Bot ID: 99');

    await fireEvent.click(screen.getByRole('tab', { name: /通知渠道/ }));
    expect(window.location.search).toBe('?section=notifications');

    const notifyForm = await screen.findByRole('form', { name: 'Telegram 通知' });
    await fireEvent.click(within(notifyForm).getByRole('button', { name: '测试连接' }));
    await within(notifyForm).findByText('@notify_bot');
    await within(notifyForm).findByText('Bot ID: 100');

    await fireEvent.click(screen.getByRole('tab', { name: /识别与元数据/ }));
    expect(window.location.search).toBe('?section=metadata');

    const metadataForm = await screen.findByRole('form', { name: '识别与元数据' });
    await fireEvent.click(within(metadataForm).getByRole('button', { name: '测试 TMDB 连接' }));
    await within(metadataForm).findByText('配置未完成');
    await within(metadataForm).findByText('invalid parameter: 未配置 TMDB API Key');

    await fireEvent.click(within(metadataForm).getByRole('button', { name: '测试模型连接' }));
    await within(metadataForm).findByText('模型: gpt-4o-mini');
    await within(metadataForm).findByText('模型在列');

    await fireEvent.click(screen.getByRole('tab', { name: /媒体库与播放/ }));
    expect(window.location.search).toBe('?section=media');

    const embyForm = await screen.findByRole('form', { name: 'Emby 联动与代理' });
    await fireEvent.click(within(embyForm).getByRole('button', { name: '测试连接' }));
    await within(embyForm).findByText('鉴权失败');
    await within(embyForm).findByText('unauthorized: Emby 认证失败或凭据无效 (401/403)');
  });

  test('supports source sites CRUD, notification channels CRUD with use_source_bot toggle, shared Emby proxy partial restart notice, and compact console info', async () => {
    let currentConfig = makeConfigResponse();
    const createdSitePayloads: unknown[] = [];
    const deletedSiteIds: string[] = [];
    const createdNotifyPayloads: unknown[] = [];
    const deletedNotifyIds: string[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(currentConfig);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/sources/sites' && method === 'POST') {
        const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
        createdSitePayloads.push(payload);
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            sources: {
              ...currentConfig.sections.sources,
              sites: [
                ...currentConfig.sections.sources.sites,
                {
                  id: String(payload.id),
                  name: String(payload.name),
                  provider: 'pan1',
                  enabled: Boolean(payload.enabled),
                  base_url: String(payload.base_url ?? 'https://123panfx.com'),
                  cookie: { configured: false, preview: null },
                  reply_message: String(payload.reply_message ?? ''),
                },
              ],
            },
          },
        };
        return jsonResponse(currentConfig, 201);
      }
      if (url === '/api/sources/sites/pan1-2' && method === 'DELETE') {
        deletedSiteIds.push('pan1-2');
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            sources: {
              ...currentConfig.sections.sources,
              sites: currentConfig.sections.sources.sites.filter((s) => s.id !== 'pan1-2'),
            },
          },
        };
        return jsonResponse(currentConfig);
      }
      if (url === '/api/notifications' && method === 'POST') {
        const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
        createdNotifyPayloads.push(payload);
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            notifications: [
              ...currentConfig.sections.notifications,
              {
                id: String(payload.id),
                name: String(payload.name),
                provider: 'telegram',
                enabled: Boolean(payload.enabled),
                use_source_bot: Boolean(payload.use_source_bot),
                bot_token: {
                  configured:
                    !payload.use_source_bot &&
                    Boolean(payload.bot_token && (payload.bot_token as { action?: string }).action === 'set'),
                  preview: null,
                },
                chat_id: Number(payload.chat_id ?? 0),
                api_url: (payload.api_url as string | null) ?? null,
              },
            ],
          },
        };
        return jsonResponse(currentConfig, 201);
      }
      if (url === '/api/notifications/tg-2' && method === 'DELETE') {
        deletedNotifyIds.push('tg-2');
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            notifications: currentConfig.sections.notifications.filter((c) => c.id !== 'tg-2'),
          },
        };
        return jsonResponse(currentConfig);
      }
      if (url === '/api/config/media.emby' && method === 'PUT') {
        const payload = JSON.parse(String(init?.body)) as {
          proxy: { enable: boolean; host: string; port: number };
          notify: { enable: boolean; path_mapping: { local_prefix: string; emby_prefix: string } };
          webhook: {
            enable: boolean;
            token: { action: 'keep' } | { action: 'clear' } | { action: 'set'; value: string };
          };
          server_url: string | null;
        };
        const nextWebhookToken =
          payload.webhook.token.action === 'clear'
            ? { configured: false, preview: null }
            : payload.webhook.token.action === 'set'
              ? { configured: true, preview: 'gen...tok' }
              : currentConfig.sections.media.emby.webhook.token;
        currentConfig = {
          ...currentConfig,
          pending_restart_sections: payload.proxy.enable ? ['media.emby.proxy'] : [],
          sections: {
            ...currentConfig.sections,
            media: {
              ...currentConfig.sections.media,
              emby: {
                ...currentConfig.sections.media.emby,
                server_url: payload.server_url,
                notify: payload.notify,
                proxy: payload.proxy,
                webhook: {
                  enable: payload.webhook.enable,
                  token: nextWebhookToken,
                },
              },
            },
          },
        };
        return jsonResponse(currentConfig);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const consoleRegion = await screen.findByLabelText('Web 控制台状态');
    expect(consoleRegion.textContent).toContain('127.0.0.1:3200');
    expect(consoleRegion.textContent).toContain('已启用');
    expect(consoleRegion.textContent).toContain('只读');

    // Sources sites CRUD
    await fireEvent.click(screen.getByRole('tab', { name: /来源与解析/ }));
    await fireEvent.click(screen.getByRole('button', { name: '添加分享站点' }));
    const createSiteForm = await screen.findByRole('form', { name: '添加分享站点' });
    expect((within(createSiteForm).getByLabelText('站点 ID') as HTMLInputElement).value).toBe('pan1-2');
    await fireEvent.input(within(createSiteForm).getByLabelText('站点名称'), {
      target: { value: '备用分享站' },
    });
    await fireEvent.input(within(createSiteForm).getByLabelText('社区地址'), {
      target: { value: 'https://mirror.pan1.example' },
    });
    await fireEvent.click(within(createSiteForm).getByRole('button', { name: '确认添加' }));

    const backupSiteForm = await screen.findByRole('form', { name: '备用分享站' });
    expect(createdSitePayloads[0]).toMatchObject({
      id: 'pan1-2',
      name: '备用分享站',
      provider: 'pan1',
      base_url: 'https://mirror.pan1.example',
    });

    await fireEvent.click(within(backupSiteForm).getByRole('button', { name: '删除' }));
    const siteDeleteDialog = await screen.findByRole('alertdialog');
    await fireEvent.click(within(siteDeleteDialog).getByRole('button', { name: '确认删除' }));
    await waitFor(() => {
      expect(deletedSiteIds).toEqual(['pan1-2']);
      expect(screen.queryByRole('form', { name: '备用分享站' })).toBeNull();
    });

    // Notifications CRUD & use_source_bot toggle
    await fireEvent.click(screen.getByRole('tab', { name: /通知渠道/ }));
    await fireEvent.click(screen.getByRole('button', { name: '添加通知渠道' }));
    const createNotifyForm = await screen.findByRole('form', { name: '添加通知渠道' });
    expect((within(createNotifyForm).getByLabelText('渠道 ID') as HTMLInputElement).value).toBe('tg-2');
    expect(within(createNotifyForm).queryByLabelText('独立 Bot Token')).toBeNull();

    await fireEvent.click(within(createNotifyForm).getByLabelText('复用消息源机器人凭据'));
    const independentTokenInput = await within(createNotifyForm).findByLabelText('独立 Bot Token');
    await fireEvent.input(independentTokenInput, { target: { value: '123456:standalone-token' } });
    await fireEvent.input(within(createNotifyForm).getByLabelText('目标 Chat ID'), {
      target: { value: '-1007788' },
    });
    await fireEvent.input(within(createNotifyForm).getByLabelText('渠道名称'), {
      target: { value: '独立通知群' },
    });
    await fireEvent.click(within(createNotifyForm).getByRole('button', { name: '确认添加' }));

    const createdNotifyForm = await screen.findByRole('form', { name: '独立通知群' });
    expect(createdNotifyPayloads[0]).toMatchObject({
      id: 'tg-2',
      name: '独立通知群',
      provider: 'telegram',
      use_source_bot: false,
      chat_id: -1007788,
      bot_token: { action: 'set', value: '123456:standalone-token' },
    });

    await fireEvent.click(within(createdNotifyForm).getByRole('button', { name: '删除' }));
    const notifyDeleteDialog = await screen.findByRole('alertdialog');
    await fireEvent.click(within(notifyDeleteDialog).getByRole('button', { name: '确认删除' }));
    await waitFor(() => {
      expect(deletedNotifyIds).toEqual(['tg-2']);
      expect(screen.queryByRole('form', { name: '独立通知群' })).toBeNull();
    });

    // Media Emby shared credentials + proxy partial restart status
    await fireEvent.click(screen.getByRole('tab', { name: /媒体库与播放/ }));
    const embyForm = await screen.findByRole('form', { name: 'Emby 联动与代理' });
    await fireEvent.input(within(embyForm).getByLabelText('Emby 服务地址'), {
      target: { value: 'http://127.0.0.1:8096' },
    });
    await fireEvent.click(within(embyForm).getByLabelText('启用播放代理'));
    await fireEvent.click(within(embyForm).getByRole('button', { name: '保存更改' }));

    await waitFor(() => {
      expect(within(embyForm).getByText('待重启生效')).toBeTruthy();
    });
    const restartBanner = await screen.findByRole('status');
    expect(restartBanner.textContent).toContain('需重启 BigBrother 服务后生效：Emby 播放代理');
  });

  test('readiness bar navigation, pending restart notice, non-blocking group switching, and dirty refresh confirm', async () => {
    let configFetchCount = 0;

    globalThis.fetch = vi.fn(async (input) => {
      const url = String(input);
      if (url === '/api/config') {
        configFetchCount += 1;
        return jsonResponse(
          makeConfigResponse({
            pending_restart_sections: ['media.server'],
          }),
        );
      }
      if (url === '/api/drives/pan123-main/auth') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      throw new Error(`unexpected fetch: ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const readiness = await screen.findByRole('region', { name: '系统链路就绪状态' });

    expect(within(readiness).getByText('2/3')).toBeTruthy();
    expect(within(readiness).getByText('已授权')).toBeTruthy();
    expect(within(readiness).getByText('未启用')).toBeTruthy();
    const restartBanner = await screen.findByRole('status');
    expect(restartBanner.textContent).toContain('需重启 BigBrother 服务后生效：Media Server');

    await fireEvent.click(screen.getByRole('tab', { name: /来源与解析/ }));
    const pan115Form = await screen.findByRole('form', { name: '115 分享解析' });
    const intervalInput = within(pan115Form).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    await fireEvent.input(intervalInput, { target: { value: '2500' } });

    await fireEvent.click(within(readiness).getByRole('button', { name: /TMDB/ }));
    await screen.findByRole('form', { name: '识别与元数据' });

    await fireEvent.click(screen.getByRole('button', { name: '刷新配置' }));
    const confirmBox = await screen.findByRole('alert');
    expect(confirmBox.textContent).toContain('有未保存更改，刷新将覆盖当前草稿');
    expect(configFetchCount).toBe(1);

    await fireEvent.click(within(confirmBox).getByRole('button', { name: '取消' }));
    await fireEvent.click(screen.getByRole('tab', { name: /来源与解析/ }));
    const restoredIntervalInput = within(
      await screen.findByRole('form', { name: '115 分享解析' }),
    ).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    expect(restoredIntervalInput.value).toBe('2500');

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

  test('disables editing across groups, drive cards, secret fields, toggles, and action buttons while manual refresh is pending', async () => {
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
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (method === 'PUT') {
        putCallCount += 1;
        return jsonResponse(makeConfigResponse());
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    const card = await screen.findByTestId('drive-card-pan123-main');
    await fireEvent.click(within(card).getByRole('button', { name: '编辑与授权 主 123 网盘' }));
    const pan123Modal = await screen.findByRole('dialog');
    const pan123FormInitial = within(pan123Modal).getByRole('form', { name: '主 123 网盘 凭据' });
    await fireEvent.click(within(pan123FormInitial).getByRole('button', { name: '修改凭据' }));

    const refreshBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
    await fireEvent.click(refreshBtn);

    await waitFor(() => {
      const busyRefreshBtn = screen.getByRole('button', { name: '刷新中...' }) as HTMLButtonElement;
      expect(busyRefreshBtn.disabled).toBe(true);
    });

    const pan123Form = screen.getByRole('form', { name: '主 123 网盘 凭据' });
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

    const driveAuthCard = screen.getByRole('article', { name: '主 123 网盘 授权状态' });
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

    await fireEvent.click(screen.getByRole('tab', { name: /来源与解析/ }));
    const pan1Form = await screen.findByRole('form', { name: '123 分享社区' });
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

    const pan115Form = screen.getByRole('form', { name: '115 分享解析' });
    const pan115Fieldset = pan115Form.querySelector('fieldset') as HTMLFieldSetElement;
    const intervalInput = within(pan115Form).getByLabelText(
      '请求最小间隔（毫秒）',
    ) as HTMLInputElement;
    expect(pan115Fieldset.disabled).toBe(true);
    expect(intervalInput.disabled).toBe(true);

    await fireEvent.submit(pan115Form);
    expect(putCallCount).toBe(0);

    await fireEvent.click(screen.getByRole('tab', { name: /媒体库与播放/ }));
    const embyForm = await screen.findByRole('form', { name: 'Emby 联动与代理' });
    const embyEnableCheckbox = within(embyForm).getByLabelText('启用增量通知') as HTMLInputElement;
    expect(embyEnableCheckbox.disabled).toBe(true);
    expect((within(embyForm).getByLabelText('Emby 服务地址') as HTMLInputElement).disabled).toBe(true);
    expect((within(embyForm).getByLabelText('Emby API Key') as HTMLInputElement).disabled).toBe(
      true,
    );
    expect(
      (within(embyForm).getByRole('button', { name: '测试连接' }) as HTMLButtonElement).disabled,
    ).toBe(true);

    const freshConfig = makeConfigResponse();
    freshConfig.sections.sources.parsers.pan115.request_interval_ms = 2200;
    freshConfig.sections.media.emby.notify.enable = true;
    resolveSecondConfig!(jsonResponse(freshConfig));

    await waitFor(() => {
      const idleRefreshBtn = screen.getByRole('button', { name: '刷新配置' }) as HTMLButtonElement;
      expect(idleRefreshBtn.disabled).toBe(false);
    });

    expect(embyEnableCheckbox.disabled).toBe(false);
    expect(embyEnableCheckbox.checked).toBe(true);

    await fireEvent.click(screen.getByRole('tab', { name: /来源与解析/ }));
    const refreshedIntervalInput = within(
      await screen.findByRole('form', { name: '115 分享解析' }),
    ).getByLabelText('请求最小间隔（毫秒）') as HTMLInputElement;
    expect(refreshedIntervalInput.disabled).toBe(false);
    expect(refreshedIntervalInput.value).toBe('2200');
  });

  test('disables editing during dirty-confirmed refresh and disables refresh while a save is in flight', async () => {
    let configFetchCount = 0;
    let resolveSecondConfig: ((value: Response) => void) | undefined;
    let resolvePutParsers: ((value: Response) => void) | undefined;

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
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/config/sources.parsers' && method === 'PUT') {
        return await new Promise<Response>((resolve) => {
          resolvePutParsers = resolve;
        });
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await fireEvent.click(await screen.findByRole('tab', { name: /来源与解析/ }));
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
    savedConfig.sections.sources.parsers.pan115.request_interval_ms = 3000;
    resolvePutParsers!(jsonResponse(savedConfig));

    await waitFor(() => {
      expect(refreshBtn.disabled).toBe(false);
      expect(saveBtn.disabled).toBe(true);
    });
    expect(intervalInput.value).toBe('3000');
  });

  test('displays drives as cards without sidebar subtree, opens split modal on click, collapses configured credentials, and syncs ?drive= URL', async () => {
    const cfg = makeMultiDriveConfigResponse();

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(cfg);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/drives/pan115-backup/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: null,
          has_refresh_token: true,
          has_cookie: true,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/drives/quark-extra/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: true,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);

    // Multi-drive config renders card grid with no sidebar drive tree and no open modal
    const cardGrid = await screen.findByTestId('drives-card-grid');
    expect(screen.queryByRole('navigation', { name: '网盘列表' })).toBeNull();
    expect(within(cardGrid).getByTestId('drive-card-pan123-main')).toBeTruthy();
    expect(within(cardGrid).getByTestId('drive-card-pan115-backup')).toBeTruthy();
    expect(within(cardGrid).getByTestId('drive-card-quark-extra')).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();

    // Clicking "编辑与授权" opens standalone Split Modal and syncs ?drive=pan115-backup
    const backupCard = within(cardGrid).getByTestId('drive-card-pan115-backup');
    await fireEvent.click(within(backupCard).getByRole('button', { name: '编辑与授权 115 备份库' }));
    const modal = await screen.findByRole('dialog');
    const inspectorForm = within(modal).getByRole('form', { name: '115 备份库 凭据' });
    expect(within(modal).getByRole('article', { name: '115 备份库 授权状态' })).toBeTruthy();
    expect(window.location.search).toContain('drive=pan115-backup');

    // Credentials on an already-authorized drive start collapsed and reveal on toggle
    expect(within(inspectorForm).queryByLabelText('Refresh Token')).toBeNull();
    await fireEvent.click(within(inspectorForm).getByRole('button', { name: '修改凭据' }));
    expect(within(inspectorForm).getByLabelText('Refresh Token')).toBeTruthy();

    // Pressing Escape when clean closes the modal and clears ?drive=
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(window.location.search).toBe('');
  });

  test('supports creating, editing, auth switching, testing, and deleting ntfy notification channels', async () => {
    let currentConfig = makeConfigResponse();
    const createdPayloads: unknown[] = [];
    const updatedPayloads: unknown[] = [];
    const deletedIds: string[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(currentConfig);
      }
      if (url === '/api/drives/pan123-main/auth' && method === 'GET') {
        return jsonResponse({
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        } satisfies DriveAuthStatus);
      }
      if (url === '/api/notifications' && method === 'POST') {
        const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
        createdPayloads.push(payload);
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            notifications: [
              ...currentConfig.sections.notifications,
              {
                id: String(payload.id),
                name: String(payload.name),
                provider: 'ntfy',
                enabled: Boolean(payload.enabled),
                server_url: String(payload.server_url || 'https://ntfy.sh'),
                topic: String(payload.topic ?? ''),
                token: {
                  configured:
                    Boolean(payload.token && (payload.token as { action?: string }).action === 'set'),
                  preview:
                    payload.token && (payload.token as { action?: string }).action === 'set'
                      ? 'tk_n...test'
                      : null,
                },
                username: String(payload.username ?? ''),
                password: {
                  configured:
                    Boolean(
                      payload.password && (payload.password as { action?: string }).action === 'set',
                    ),
                  preview: null,
                },
                title: String(payload.title || 'BigBrother'),
                priority: Number(payload.priority ?? 3),
                tags: Array.isArray(payload.tags) ? (payload.tags as string[]) : [],
              },
            ],
          },
        };
        return jsonResponse(currentConfig, 201);
      }
      if (url === '/api/notifications/ntfy-main' && method === 'PUT') {
        const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
        updatedPayloads.push(payload);
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            notifications: currentConfig.sections.notifications.map((ch) =>
              ch.id === 'ntfy-main'
                ? {
                    id: 'ntfy-main',
                    name: String(payload.name),
                    provider: 'ntfy',
                    enabled: Boolean(payload.enabled),
                    server_url: String(payload.server_url || 'https://ntfy.sh'),
                    topic: String(payload.topic ?? ''),
                    token: { configured: false, preview: null },
                    username: String(payload.username ?? ''),
                    password: { configured: true, preview: null },
                    title: String(payload.title || 'BigBrother'),
                    priority: Number(payload.priority ?? 3),
                    tags: Array.isArray(payload.tags) ? (payload.tags as string[]) : [],
                  }
                : ch,
            ),
          },
        };
        return jsonResponse(currentConfig);
      }
      if (url === '/api/notifications/ntfy-main/test' && method === 'POST') {
        return jsonResponse({
          target: 'notification:ntfy-main',
          ok: true,
          checked_at: '2026-12-25T03:00:00Z',
          message: 'ntfy 测试推送已发送至主题「media-alerts」（消息 ID: ntfy-msg-1）',
          details: {
            kind: 'ntfy',
            server_url: 'https://ntfy.example.com/app',
            topic: 'media-alerts',
            message_id: 'ntfy-msg-1',
          },
          error: null,
        });
      }
      if (url === '/api/notifications/ntfy-main' && method === 'DELETE') {
        deletedIds.push('ntfy-main');
        currentConfig = {
          ...currentConfig,
          sections: {
            ...currentConfig.sections,
            notifications: currentConfig.sections.notifications.filter((ch) => ch.id !== 'ntfy-main'),
          },
        };
        return jsonResponse(currentConfig);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await screen.findByLabelText('Web 控制台状态');
    await fireEvent.click(screen.getByRole('tab', { name: /通知渠道/ }));

    // Toolbar copy reflects both Telegram and ntfy
    expect(screen.getByText(/支持 Telegram 与 ntfy 多渠道并行发送/)).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '添加通知渠道' }));
    const createForm = await screen.findByRole('form', { name: '添加通知渠道' });

    await fireEvent.change(within(createForm).getByLabelText('通知类型'), {
      target: { value: 'ntfy' },
    });
    expect((within(createForm).getByLabelText('渠道 ID') as HTMLInputElement).value).toBe('ntfy-main');
    expect((within(createForm).getByLabelText('渠道名称') as HTMLInputElement).value).toBe('ntfy 通知');

    // Switching provider in a new draft counts as dirty so refresh requires confirmation
    await fireEvent.click(screen.getByRole('button', { name: '刷新配置' }));
    const refreshConfirm = await screen.findByRole('alert');
    expect(refreshConfirm.textContent).toContain('有未保存更改，刷新将覆盖当前草稿');
    expect((within(createForm).getByLabelText('渠道 ID') as HTMLInputElement).value).toBe('ntfy-main');
    expect((within(createForm).getByLabelText('渠道名称') as HTMLInputElement).value).toBe('ntfy 通知');
    await fireEvent.click(within(refreshConfirm).getByRole('button', { name: '取消' }));

    // Submit empty topic shows client-side field validation (summary banner + field error)
    await fireEvent.click(within(createForm).getByRole('button', { name: '确认添加' }));
    expect(within(createForm).getAllByText('启用 ntfy 通知渠道时目标主题不能为空')).toHaveLength(2);

    // Switching provider clears stale validation errors from the previous provider
    await fireEvent.change(within(createForm).getByLabelText('通知类型'), {
      target: { value: 'telegram' },
    });
    expect(within(createForm).queryByText('启用 ntfy 通知渠道时目标主题不能为空')).toBeNull();
    await fireEvent.change(within(createForm).getByLabelText('通知类型'), {
      target: { value: 'ntfy' },
    });

    await fireEvent.input(within(createForm).getByLabelText('目标主题'), {
      target: { value: 'media-alerts' },
    });
    await fireEvent.input(within(createForm).getByLabelText('服务地址'), {
      target: { value: 'https://ntfy.example.com/app' },
    });
    await fireEvent.click(within(createForm).getByRole('radio', { name: 'Access Token' }));
    await fireEvent.input(within(createForm).getByLabelText('Access Token'), {
      target: { value: 'tk_ntfy_test_1234' },
    });
    await fireEvent.input(within(createForm).getByLabelText('默认标签'), {
      target: { value: 'media, done' },
    });
    await fireEvent.change(within(createForm).getByLabelText('推送优先级'), {
      target: { value: '4' },
    });
    await fireEvent.click(within(createForm).getByRole('button', { name: '确认添加' }));

    const ntfyForm = await screen.findByRole('form', { name: 'ntfy 通知' });
    expect(createdPayloads[0]).toMatchObject({
      id: 'ntfy-main',
      name: 'ntfy 通知',
      provider: 'ntfy',
      server_url: 'https://ntfy.example.com/app',
      topic: 'media-alerts',
      token: { action: 'set', value: 'tk_ntfy_test_1234' },
      username: '',
      password: { action: 'clear' },
      priority: 4,
      tags: ['media', 'done'],
    });

    // Clear push-side-effect notice is displayed on ntfy card
    expect(
      within(ntfyForm).getByText(/测试连接」会向已保存的 ntfy 主题实际发送一条低优先级测试推送/),
    ).toBeTruthy();

    // Test connectivity shows structured message_id detail chip
    await fireEvent.click(within(ntfyForm).getByRole('button', { name: '测试连接' }));
    await waitFor(() => {
      expect(within(ntfyForm).getByText('消息 ID: ntfy-msg-1')).toBeTruthy();
    });

    // Switch auth mode to Basic Auth and save
    await fireEvent.click(within(ntfyForm).getByRole('radio', { name: '用户名密码' }));
    await fireEvent.input(within(ntfyForm).getByLabelText('用户名'), {
      target: { value: 'ops' },
    });
    await fireEvent.input(within(ntfyForm).getByLabelText('密码'), {
      target: { value: 'pw-ntfy-secret' },
    });
    await fireEvent.click(within(ntfyForm).getByRole('button', { name: '保存更改' }));
    await waitFor(() => {
      expect(updatedPayloads[0]).toMatchObject({
        provider: 'ntfy',
        token: { action: 'clear' },
        username: 'ops',
        password: { action: 'set', value: 'pw-ntfy-secret' },
      });
    });

    // Delete channel
    await fireEvent.click(within(ntfyForm).getByRole('button', { name: '删除' }));
    const deleteDialog = await screen.findByRole('alertdialog');
    await fireEvent.click(within(deleteDialog).getByRole('button', { name: '确认删除' }));
    await waitFor(() => {
      expect(deletedIds).toEqual(['ntfy-main']);
      expect(screen.queryByRole('form', { name: 'ntfy 通知' })).toBeNull();
    });
  });

  test('enables Emby Webhook, generates random token, copies draft URL, saves, and clears token', async () => {
    let currentConfig = makeConfigResponse();
    const savedPayloads: Array<Record<string, unknown>> = [];
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url === '/api/config' && method === 'GET') {
        return jsonResponse(currentConfig);
      }
      if (url.startsWith('/api/drives/') && url.endsWith('/auth')) {
        const status: DriveAuthStatus = {
          credentials_configured: true,
          status: 'authorized',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        };
        return jsonResponse(status);
      }
      if (url === '/api/config/media.emby' && method === 'PUT') {
        const payload = JSON.parse(String(init?.body)) as {
          server_url: string | null;
          notify: { enable: boolean; path_mapping: { local_prefix: string; emby_prefix: string } };
          proxy: { enable: boolean; host: string; port: number };
          webhook: {
            enable: boolean;
            token: { action: 'keep' } | { action: 'clear' } | { action: 'set'; value: string };
          };
        };
        savedPayloads.push(payload);
        const nextToken =
          payload.webhook.token.action === 'clear'
            ? { configured: false, preview: null }
            : payload.webhook.token.action === 'set'
              ? { configured: true, preview: 'abcd...wxyz' }
              : currentConfig.sections.media.emby.webhook.token;
        currentConfig = {
          ...currentConfig,
          pending_restart_sections: [],
          sections: {
            ...currentConfig.sections,
            media: {
              ...currentConfig.sections.media,
              emby: {
                ...currentConfig.sections.media.emby,
                server_url: payload.server_url,
                notify: payload.notify,
                proxy: payload.proxy,
                webhook: {
                  enable: payload.webhook.enable,
                  token: nextToken,
                },
              },
            },
          },
        };
        return jsonResponse(currentConfig);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(SettingsPage);
    await screen.findByLabelText('Web 控制台状态');
    await fireEvent.click(screen.getByRole('tab', { name: /媒体库与播放/ }));

    const embyForm = await screen.findByRole('form', { name: 'Emby 联动与代理' });
    const urlInput = within(embyForm).getByLabelText('回调地址') as HTMLInputElement;
    expect(urlInput.value).toBe(`${window.location.origin}/api/webhooks/emby`);

    // Enable webhook and generate random token
    await fireEvent.click(within(embyForm).getByLabelText('启用 Webhook 回调'));
    await fireEvent.click(within(embyForm).getByRole('button', { name: '随机生成' }));

    const tokenInput = within(embyForm).getByLabelText('回调密钥') as HTMLInputElement;
    const generatedToken = tokenInput.value;
    expect(generatedToken.length).toBeGreaterThanOrEqual(24);
    const expectedDraftUrl = `${window.location.origin}/api/webhooks/emby?token=${encodeURIComponent(generatedToken)}`;
    expect(urlInput.value).toBe(expectedDraftUrl);

    // Copy draft URL before saving
    await fireEvent.click(within(embyForm).getByRole('button', { name: '复制地址' }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(expectedDraftUrl);
    });

    // Save changes -> webhook enabled, token masked, <YOUR_TOKEN> placeholder shown
    await fireEvent.click(within(embyForm).getByRole('button', { name: '保存更改' }));
    await waitFor(() => {
      expect(savedPayloads.length).toBe(1);
    });
    expect(savedPayloads[0]).toMatchObject({
      webhook: {
        enable: true,
        token: { action: 'set', value: generatedToken },
      },
    });
    await waitFor(() => {
      expect(urlInput.value).toBe(`${window.location.origin}/api/webhooks/emby?token=<YOUR_TOKEN>`);
    });

    // Clear token and save -> back to open URL
    await fireEvent.click(within(embyForm).getByRole('button', { name: '清除' }));
    expect(urlInput.value).toBe(`${window.location.origin}/api/webhooks/emby`);
    await fireEvent.click(within(embyForm).getByRole('button', { name: '保存更改' }));
    await waitFor(() => {
      expect(savedPayloads.length).toBe(2);
    });
    expect(savedPayloads[1]).toMatchObject({
      webhook: {
        enable: true,
        token: { action: 'clear' },
      },
    });
    await waitFor(() => {
      expect(urlInput.value).toBe(`${window.location.origin}/api/webhooks/emby`);
    });
  });
});
