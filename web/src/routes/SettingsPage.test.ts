// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type { ConfigResponse, Pan123AuthStatus } from '../lib/api';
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

    const testBtn = screen.getByRole('button', { name: '测试连接' }) as HTMLButtonElement;
    const reauthBtn = screen.getByRole('button', { name: '重新授权' }) as HTMLButtonElement;
    const clearBtn = screen.getByRole('button', { name: '清除令牌缓存' }) as HTMLButtonElement;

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
