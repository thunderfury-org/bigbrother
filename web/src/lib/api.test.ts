import { afterEach, describe, expect, test, vi } from 'vitest';
import {
  ApiError,
  clearDriveAuthCache,
  cleanupOrphanDriveFile,
  createDrive,
  createNotification,
  createSourceSite,
  deleteDrive,
  deleteLibraryEpisode,
  deleteLibraryItem,
  deleteLibrarySeason,
  deleteMediaDirs,
  deleteNotification,
  deleteShadowedDriveFile,
  deleteSourceSite,
  getConfig,
  getDriveAuthStatus,
  getImport,
  getLibraryAnomalies,
  getLibraryItemDetail,
  getLibrarySync,
  importCommunityThreads,
  importShareUrl,
  listDrives,
  listImports,
  listLibraryItems,
  listMediaDirs,
  listNotifications,
  listSourceSites,
  pollDriveQrAuth,
  probeLibraryFile,
  reauthorizeDriveAuth,
  reorderDrives,
  searchCommunityThreads,
  searchFiles,
  searchMediaDirs,
  startDriveQrAuth,
  startLibrarySync,
  testDriveAuth,
  testIntegrationConnection,
  testNotificationConnection,
  testSourceSiteConnection,
  updateConfigSection,
  updateDrive,
  updateNotification,
  updateSourceSite,
} from './api';

afterEach(() => {
  vi.unstubAllGlobals();
});

function stubFetchOnce(payload: unknown, init: ResponseInit = { status: 200 }) {
  const fetchMock = vi.fn<typeof fetch>(async () => new Response(JSON.stringify(payload), {
    ...init,
    headers: { 'content-type': 'application/json' },
  }));
  vi.stubGlobal('fetch', fetchMock);
  return fetchMock;
}

function stubFetchPlainOnce(body: string, init: ResponseInit) {
  const fetchMock = vi.fn<typeof fetch>(async () => new Response(body, init));
  vi.stubGlobal('fetch', fetchMock);
  return fetchMock;
}

describe('listImports', () => {
  test('calls /api/imports with no query params when filter is empty', async () => {
    const fetchMock = stubFetchOnce({ items: [], next_cursor: null });

    const page = await listImports({});

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/imports');
    expect(page).toEqual({ items: [], next_cursor: null });
  });

  test('serializes filters into query string', async () => {
    const fetchMock = stubFetchOnce({ items: [], next_cursor: null });

    await listImports({
      status: 'failed',
      source_kind: 'quark',
      since: '2026-05-01T00:00:00Z',
      until: '2026-05-23T00:00:00Z',
      cursor: 42,
      limit: 50,
    });

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe(
      '/api/imports?status=failed&source_kind=quark&since=2026-05-01T00%3A00%3A00Z&until=2026-05-23T00%3A00%3A00Z&cursor=42&limit=50',
    );
  });

  test('serializes cursor=0 (boundary, not skipped as falsy)', async () => {
    const fetchMock = stubFetchOnce({ items: [], next_cursor: null });

    await listImports({ cursor: 0 });

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/imports?cursor=0');
  });

  test('treats null next_cursor as no more pages', async () => {
    stubFetchOnce({ items: [{ id: 1 }], next_cursor: null });

    const page = await listImports({});

    expect(page.next_cursor).toBeNull();
  });
});

describe('getImport', () => {
  test('calls /api/imports/{id}', async () => {
    const fetchMock = stubFetchOnce({ id: 123, status: 'succeeded' });

    const detail = await getImport(123);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/imports/123');
    expect(detail).toMatchObject({ id: 123, status: 'succeeded' });
  });
});

describe('searchFiles', () => {
  test('omits q when keyword is empty (server treats it as empty default)', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await searchFiles('', 50);

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/files?limit=50');
  });

  test('serializes keyword and limit', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await searchFiles('movie 2024 BD', 100);

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/files?q=movie+2024+BD&limit=100');
  });
});

describe('searchCommunityThreads', () => {
  test('serializes keyword and limit', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await searchCommunityThreads('黑镜', 50);

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/community/threads?q=%E9%BB%91%E9%95%9C&limit=50');
  });
});

describe('importCommunityThreads', () => {
  test('posts selected thread ids', async () => {
    const fetchMock = stubFetchOnce({ results: [] });

    await importCommunityThreads([50570, 28311]);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/community/threads/import');
    expect(init).toMatchObject({ method: 'POST' });
    expect(JSON.parse(String(init?.body))).toEqual({ tids: [50570, 28311] });
  });
});


describe('importShareUrl', () => {
  test('posts url and optional description', async () => {
    const fetchMock = stubFetchOnce({ url: 'https://www.123684.com/s/share-key', status: 'succeeded' });

    const result = await importShareUrl('https://www.123684.com/s/share-key', 'operator note');

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/shares/import');
    expect(init).toMatchObject({ method: 'POST' });
    expect(JSON.parse(String(init?.body))).toEqual({
      url: 'https://www.123684.com/s/share-key',
      description: 'operator note',
    });
    expect(result.status).toBe('succeeded');
  });

  test('omits description when not provided', async () => {
    const fetchMock = stubFetchOnce({ url: 'https://115.com/s/share115?rc=recv', status: 'skipped' });

    await importShareUrl('https://115.com/s/share115?rc=recv');

    const [, init] = fetchMock.mock.calls[0];
    expect(JSON.parse(String(init?.body))).toEqual({
      url: 'https://115.com/s/share115?rc=recv',
    });
  });

  test('rejects non-2xx with ApiError', async () => {
    stubFetchPlainOnce('url must not be empty', { status: 400 });

    await expect(importShareUrl('  ')).rejects.toMatchObject({
      status: 400,
      body: 'url must not be empty',
    });
  });
});

describe('listMediaDirs', () => {
  test('calls /api/media-dirs with no query when parent is omitted', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await listMediaDirs();

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/media-dirs');
  });

  test('serializes parent_id', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await listMediaDirs('12');

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/media-dirs?parent_id=12');
  });
});

describe('searchMediaDirs', () => {
  test('serializes keyword', async () => {
    const fetchMock = stubFetchOnce({ items: [] });

    await searchMediaDirs('bad 2024');

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/media-dirs?q=bad+2024');
  });
});

describe('deleteMediaDirs', () => {
  test('posts items including media_item_id, media_type, and tmdb_id to /api/media-dirs/delete', async () => {
    const fetchMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetchMock);

    await deleteMediaDirs([
      {
        dir_id: '21',
        relative_path: '电影/Inception (2010) {tmdb-27205}',
        media_item_id: 21,
        media_type: 'movie',
        tmdb_id: 27205,
      },
    ]);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/media-dirs/delete');
    expect(init).toMatchObject({ method: 'POST' });
    expect(JSON.parse(String(init?.body))).toEqual({
      items: [
        {
          dir_id: '21',
          relative_path: '电影/Inception (2010) {tmdb-27205}',
          media_item_id: 21,
          media_type: 'movie',
          tmdb_id: 27205,
        },
      ],
    });
  });

  test('listMediaDirs and searchMediaDirs preserve multi-drive badges', async () => {
    const page = {
      items: [
        {
          dir_id: '42',
          display_name: '盗梦空间 (2010)',
          deletable: true,
          relative_path: '电影/盗梦空间 (2010) {tmdb-27205}',
          media_item_id: 42,
          media_type: 'movie',
          tmdb_id: 27205,
          library_file_count: 2,
          drive_ids: ['pan123-main', 'quark-main'],
          drives: [
            { drive_id: 'pan123-main', drive_name: '主 123', provider: 'pan123' },
            { drive_id: 'quark-main', drive_name: '夸克库', provider: 'quark' },
          ],
        },
      ],
    };
    stubFetchOnce(page);
    await expect(listMediaDirs('电影')).resolves.toEqual(page);

    stubFetchOnce(page);
    await expect(searchMediaDirs('盗梦')).resolves.toEqual(page);
  });

  test('rejects non-2xx with ApiError', async () => {
    stubFetchPlainOnce('not a media directory', { status: 400 });

    await expect(
      deleteMediaDirs([{ dir_id: '2', relative_path: '电影' }]),
    ).rejects.toMatchObject({
      status: 400,
      body: 'not a media directory',
    });
  });
});


describe('librarySync', () => {
  test('getLibrarySync calls GET /api/library/sync', async () => {
    const payload = {
      status: 'idle',
      started_at: null,
      finished_at: null,
      created: 0,
      modified: 0,
      deleted: 0,
      unchanged: 0,
    };
    const fetchMock = stubFetchOnce(payload);

    await expect(getLibrarySync()).resolves.toEqual(payload);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/library/sync');
  });

  test('startLibrarySync accepts 202 running payload', async () => {
    const payload = {
      status: 'running',
      started_at: '2026-08-27T12:00:00Z',
      finished_at: null,
      created: 0,
      modified: 0,
      deleted: 0,
      unchanged: 0,
    };
    const fetchMock = stubFetchOnce(payload, { status: 202 });

    await expect(startLibrarySync()).resolves.toEqual(payload);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/library/sync');
    expect(init).toMatchObject({ method: 'POST' });
  });

  test('startLibrarySync sends target drive_id JSON when provided', async () => {
    const payload = {
      status: 'running',
      started_at: '2026-08-27T12:00:00Z',
      finished_at: null,
      target_drive_id: 'pan115-main',
      created: 0,
      modified: 0,
      deleted: 0,
      unchanged: 0,
      conflict_count: 0,
      conflicts: [],
      drives: [],
    };
    const fetchMock = stubFetchOnce(payload, { status: 202 });

    await expect(startLibrarySync('pan115-main')).resolves.toEqual(payload);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/library/sync');
    expect(init).toMatchObject({
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
    });
    expect(JSON.parse(String(init?.body))).toEqual({ drive_id: 'pan115-main' });
  });

  test('startLibrarySync treats 409 as current running status', async () => {
    const payload = {
      status: 'running',
      started_at: '2026-08-27T12:00:00Z',
      finished_at: null,
      created: 0,
      modified: 0,
      deleted: 0,
      unchanged: 0,
    };
    stubFetchOnce(payload, { status: 409 });

    await expect(startLibrarySync()).resolves.toEqual(payload);
  });

  test('startLibrarySync rejects other errors', async () => {
    stubFetchPlainOnce('library sync service not available', { status: 503 });

    await expect(startLibrarySync()).rejects.toMatchObject({
      status: 503,
      body: 'library sync service not available',
    });
  });
});

describe('error handling', () => {
  test('rejects non-2xx with ApiError carrying status and body', async () => {
    stubFetchPlainOnce('invalid status: bogus', { status: 400 });

    await expect(listImports({ status: 'bogus' })).rejects.toBeInstanceOf(ApiError);

    stubFetchPlainOnce('invalid status: bogus', { status: 400 });
    try {
      await listImports({ status: 'bogus' });
      expect.unreachable('should have thrown');
    } catch (err) {
      expect(err).toBeInstanceOf(ApiError);
      expect((err as ApiError).status).toBe(400);
      expect((err as ApiError).body).toBe('invalid status: bogus');
    }
  });

  test('500 surfaces as ApiError', async () => {
    stubFetchPlainOnce('internal', { status: 500 });

    await expect(getImport(1)).rejects.toMatchObject({
      status: 500,
      body: 'internal',
    });
  });
});

describe('config settings API', () => {
  test('getConfig calls GET /api/config', async () => {
    const payload = {
      config_path: './data/config/config.yaml',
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
            username: 'alice',
            password: { configured: true, preview: null },
            auth_server_base_url: 'https://api.oplist.org',
          },
        ],
      },
    };
    const fetchMock = stubFetchOnce(payload);

    await expect(getConfig()).resolves.toEqual(payload);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/config');
  });

  test('drives CRUD and reorder endpoints call /api/drives*', async () => {
    const listMock = stubFetchOnce({ drives: [] });
    await expect(listDrives()).resolves.toEqual({ drives: [] });
    expect(listMock.mock.calls[0][0]).toBe('/api/drives');

    const cfgResp = {
      config_path: './data/config/config.yaml',
      pending_restart_sections: [],
      readonly_sections: ['console'],
      sections: { drives: [] },
    };
    const createMock = stubFetchOnce(cfgResp, { status: 201 });
    await createDrive({
      id: 'pan123-main',
      name: '主 123',
      provider: 'pan123',
      enabled: true,
      priority: 100,
      remote_path: '/Media',
      username: 'alice',
      password: { action: 'set', value: 'pw' },
      auth_server_base_url: 'https://api.oplist.org',
    });
    expect(createMock.mock.calls[0][0]).toBe('/api/drives');
    expect(createMock.mock.calls[0][1]).toMatchObject({ method: 'POST' });

    const updateMock = stubFetchOnce(cfgResp);
    await updateDrive('pan123-main', {
      name: '主 123',
      provider: 'pan123',
      enabled: true,
      priority: 100,
      remote_path: '/Media',
      username: 'alice',
      password: { action: 'keep' },
      auth_server_base_url: 'https://api.oplist.org',
    });
    expect(updateMock.mock.calls[0][0]).toBe('/api/drives/pan123-main');
    expect(updateMock.mock.calls[0][1]).toMatchObject({ method: 'PUT' });

    const reorderMock = stubFetchOnce(cfgResp);
    await reorderDrives(['pan123-b', 'pan123-main']);
    expect(reorderMock.mock.calls[0][0]).toBe('/api/drives/reorder');
    expect(reorderMock.mock.calls[0][1]).toMatchObject({ method: 'PUT' });
    expect(JSON.parse(String(reorderMock.mock.calls[0][1]?.body))).toEqual({
      drive_ids: ['pan123-b', 'pan123-main'],
    });

    const deleteMock = stubFetchOnce(cfgResp);
    await deleteDrive('pan123-main');
    expect(deleteMock.mock.calls[0][0]).toBe('/api/drives/pan123-main');
    expect(deleteMock.mock.calls[0][1]).toMatchObject({ method: 'DELETE' });
  });

  test('createDrive and updateDrive support pan115 and quark payloads', async () => {
    const cfgResp = {
      config_path: './data/config/config.yaml',
      pending_restart_sections: [],
      readonly_sections: ['console'],
      sections: { drives: [] },
    };

    const pan115Mock = stubFetchOnce(cfgResp, { status: 201 });
    await createDrive({
      id: 'pan115-main',
      name: '115 主盘',
      provider: 'pan115',
      enabled: true,
      priority: 90,
      remote_path: '/Media',
      client_id: 'cid-115',
      refresh_token: { action: 'set', value: 'rt-secret' },
      cookie: { action: 'set', value: 'UID=1; CID=2; SEID=3' },
    });
    expect(JSON.parse(String(pan115Mock.mock.calls[0][1]?.body))).toEqual({
      id: 'pan115-main',
      name: '115 主盘',
      provider: 'pan115',
      enabled: true,
      priority: 90,
      remote_path: '/Media',
      client_id: 'cid-115',
      refresh_token: { action: 'set', value: 'rt-secret' },
      cookie: { action: 'set', value: 'UID=1; CID=2; SEID=3' },
    });

    const quarkMock = stubFetchOnce(cfgResp);
    await updateDrive('quark-main', {
      name: '夸克盘',
      provider: 'quark',
      enabled: true,
      priority: 80,
      remote_path: '/Video',
      cookie: { action: 'clear' },
    });
    expect(quarkMock.mock.calls[0][0]).toBe('/api/drives/quark-main');
    expect(JSON.parse(String(quarkMock.mock.calls[0][1]?.body))).toEqual({
      name: '夸克盘',
      provider: 'quark',
      enabled: true,
      priority: 80,
      remote_path: '/Video',
      cookie: { action: 'clear' },
    });
  });

  test('updateConfigSection sends PUT /api/config/{section} with JSON payload', async () => {
    const updated = {
      config_path: './data/config/config.yaml',
      pending_restart_sections: ['media.server'],
      readonly_sections: ['console'],
      sections: {},
    };
    const fetchMock = stubFetchOnce(updated);

    const resp = await updateConfigSection('media.server', {
      host: '0.0.0.0',
      port: 3101,
      advertise_base_url: 'https://media.example.com',
      strm_path_prefix: '/d',
    });

    expect(resp).toEqual(updated);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/config/media.server');
    expect(init).toMatchObject({
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
    });
    expect(JSON.parse(String(init?.body))).toEqual({
      host: '0.0.0.0',
      port: 3101,
      advertise_base_url: 'https://media.example.com',
      strm_path_prefix: '/d',
    });
  });

  test('updateConfigSection surfaces 400 validation errors via ApiError', async () => {
    const errorBody = JSON.stringify({
      error: 'pan115.request_interval_ms: 间隔不能小于 0',
      errors: [{ field: 'pan115.request_interval_ms', message: '间隔不能小于 0' }],
    });
    stubFetchPlainOnce(errorBody, { status: 400 });

    await expect(
      updateConfigSection('sources.parsers', { pan115: { request_interval_ms: -1 } }),
    ).rejects.toMatchObject({
      status: 400,
      body: errorBody,
    });
  });

  test('sources sites and notifications CRUD endpoints call expected routes', async () => {
    const listSitesMock = stubFetchOnce({ sites: [] });
    await expect(listSourceSites()).resolves.toEqual({ sites: [] });
    expect(listSitesMock.mock.calls[0][0]).toBe('/api/sources/sites');

    const cfgResp = {
      config_path: './data/config/config.yaml',
      pending_restart_sections: [],
      readonly_sections: ['console'],
      sections: {},
    };
    const createSiteMock = stubFetchOnce(cfgResp, { status: 201 });
    await createSourceSite({
      id: 'pan1-main',
      name: '123 分享社区',
      provider: 'pan1',
      enabled: true,
      base_url: 'https://123panfx.com',
      cookie: { action: 'set', value: 'bbs_sid=abc' },
      reply_message: 'ok',
    });
    expect(createSiteMock.mock.calls[0][0]).toBe('/api/sources/sites');
    expect(createSiteMock.mock.calls[0][1]).toMatchObject({ method: 'POST' });

    const updateSiteMock = stubFetchOnce(cfgResp);
    await updateSourceSite('pan1-main', {
      name: '主社区',
      provider: 'pan1',
      enabled: true,
      base_url: 'https://123panfx.com',
      cookie: { action: 'keep' },
      reply_message: '感谢',
    });
    expect(updateSiteMock.mock.calls[0][0]).toBe('/api/sources/sites/pan1-main');
    expect(updateSiteMock.mock.calls[0][1]).toMatchObject({ method: 'PUT' });

    const delSiteMock = stubFetchOnce(cfgResp);
    await deleteSourceSite('pan1-main');
    expect(delSiteMock.mock.calls[0][0]).toBe('/api/sources/sites/pan1-main');
    expect(delSiteMock.mock.calls[0][1]).toMatchObject({ method: 'DELETE' });

    const listNotifyMock = stubFetchOnce({ notifications: [] });
    await expect(listNotifications()).resolves.toEqual({ notifications: [] });
    expect(listNotifyMock.mock.calls[0][0]).toBe('/api/notifications');

    const createNotifyMock = stubFetchOnce(cfgResp, { status: 201 });
    await createNotification({
      id: 'tg-main',
      name: '主推送',
      provider: 'telegram',
      enabled: true,
      use_source_bot: true,
      bot_token: { action: 'keep' },
      chat_id: -10012345,
      api_url: '',
    });
    expect(createNotifyMock.mock.calls[0][0]).toBe('/api/notifications');
    expect(createNotifyMock.mock.calls[0][1]).toMatchObject({ method: 'POST' });

    const updateNotifyMock = stubFetchOnce(cfgResp);
    await updateNotification('tg-main', {
      name: '群通知',
      provider: 'telegram',
      enabled: true,
      use_source_bot: false,
      bot_token: { action: 'set', value: '123:tok' },
      chat_id: -100999,
      api_url: '',
    });
    expect(updateNotifyMock.mock.calls[0][0]).toBe('/api/notifications/tg-main');
    expect(updateNotifyMock.mock.calls[0][1]).toMatchObject({ method: 'PUT' });

    const delNotifyMock = stubFetchOnce(cfgResp);
    await deleteNotification('tg-main');
    expect(delNotifyMock.mock.calls[0][0]).toBe('/api/notifications/tg-main');
    expect(delNotifyMock.mock.calls[0][1]).toMatchObject({ method: 'DELETE' });
  });
});

describe('per-drive auth API', () => {
  const sampleStatus = {
    credentials_configured: true,
    status: 'authorized',
    expires_at: '2030-01-01T00:00:00Z',
    has_refresh_token: true,
    has_cookie: false,
    last_check: {
      action: 'test',
      ok: true,
      checked_at: '2026-12-14T07:00:00Z',
      message: '连接测试成功，根目录共有 2 个条目',
      error: null,
      root_entry_count: 2,
    },
  };

  test('getDriveAuthStatus calls GET /api/drives/{drive_id}/auth', async () => {
    const fetchMock = stubFetchOnce(sampleStatus);

    await expect(getDriveAuthStatus('pan123-main')).resolves.toEqual(sampleStatus);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/drives/pan123-main/auth');
  });

  test('testDriveAuth posts to /api/drives/{drive_id}/auth/test', async () => {
    const fetchMock = stubFetchOnce(sampleStatus);

    await expect(testDriveAuth('pan123-main')).resolves.toEqual(sampleStatus);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/drives/pan123-main/auth/test');
    expect(init).toMatchObject({ method: 'POST' });
  });

  test('reauthorizeDriveAuth posts to /api/drives/{drive_id}/auth/reauthorize', async () => {
    const fetchMock = stubFetchOnce(sampleStatus);

    await expect(reauthorizeDriveAuth('pan123-main')).resolves.toEqual(sampleStatus);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/drives/pan123-main/auth/reauthorize');
    expect(init).toMatchObject({ method: 'POST' });
  });

  test('clearDriveAuthCache posts to /api/drives/{drive_id}/auth/cache/clear', async () => {
    const cleared = {
      credentials_configured: true,
      status: 'unauthorized',
      expires_at: null,
      has_refresh_token: false,
      has_cookie: false,
      last_check: null,
    };
    const fetchMock = stubFetchOnce(cleared);

    await expect(clearDriveAuthCache('pan123-main')).resolves.toEqual(cleared);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/drives/pan123-main/auth/cache/clear');
    expect(init).toMatchObject({ method: 'POST' });
  });

  test('surfaces structured drive_auth error payload via ApiError', async () => {
    const body = JSON.stringify({
      error: 'unauthorized: invalid token',
      drive_auth: { ...sampleStatus, status: 'unauthorized' },
    });
    stubFetchPlainOnce(body, { status: 401 });

    await expect(testDriveAuth('pan123-main')).rejects.toMatchObject({
      status: 401,
      body,
    });
  });

  test('startDriveQrAuth and pollDriveQrAuth call pan115 QR endpoints', async () => {
    const startPayload = {
      session_id: 'sess-1',
      mode: 'hybrid',
      qrcode_url: 'https://115.com/qr/1',
      qrcode_svg: '<svg/>',
      expires_in: 300,
    };
    const startMock = stubFetchOnce(startPayload);
    await expect(startDriveQrAuth('pan115-main', true)).resolves.toEqual(startPayload);
    const [startUrl, startInit] = startMock.mock.calls[0];
    expect(startUrl).toBe('/api/drives/pan115-main/auth/qrcode');
    expect(startInit).toMatchObject({ method: 'POST' });
    expect(JSON.parse(String(startInit?.body))).toEqual({ openapi_only: true });

    const pollPayload = {
      status: 'confirmed',
      mode: 'hybrid',
      has_cookie: true,
      drive_auth: { ...sampleStatus, has_cookie: true },
    };
    const pollMock = stubFetchOnce(pollPayload);
    await expect(pollDriveQrAuth('pan115-main', 'sess-1')).resolves.toEqual(pollPayload);
    expect(pollMock.mock.calls[0][0]).toBe('/api/drives/pan115-main/auth/qrcode/sess-1');
  });
});

describe('integration connectivity API', () => {
  test('testIntegrationConnection posts to /api/integrations/{target}/test for all builtin targets', async () => {
    for (const target of ['sources.telegram', 'tmdb', 'llm', 'emby'] as const) {
      const payload = {
        target,
        ok: true,
        checked_at: '2026-12-14T08:00:00Z',
        message: `${target} ok`,
        details: null,
        error: null,
      };
      const fetchMock = stubFetchOnce(payload);

      await expect(testIntegrationConnection(target)).resolves.toEqual(payload);
      const [url, init] = fetchMock.mock.calls[0];
      expect(url).toBe(`/api/integrations/${target}/test`);
      expect(init).toMatchObject({ method: 'POST' });
    }
  });

  test('testSourceSiteConnection and testNotificationConnection post to scoped test routes', async () => {
    const sitePayload = {
      target: 'site:pan1-main',
      ok: true,
      checked_at: '2026-12-14T08:00:00Z',
      message: 'site ok',
      details: { kind: 'pan1', uid: 123 },
      error: null,
    };
    const siteMock = stubFetchOnce(sitePayload);
    await expect(testSourceSiteConnection('pan1-main')).resolves.toEqual(sitePayload);
    expect(siteMock.mock.calls[0]).toMatchObject([
      '/api/sources/sites/pan1-main/test',
      { method: 'POST' },
    ]);

    const notifyPayload = {
      target: 'notification:tg-main',
      ok: true,
      checked_at: '2026-12-14T08:00:00Z',
      message: 'notify ok',
      details: { kind: 'telegram', bot_id: 99 },
      error: null,
    };
    const notifyMock = stubFetchOnce(notifyPayload);
    await expect(testNotificationConnection('tg-main')).resolves.toEqual(notifyPayload);
    expect(notifyMock.mock.calls[0]).toMatchObject([
      '/api/notifications/tg-main/test',
      { method: 'POST' },
    ]);
  });

  test('testIntegrationConnection surfaces 400, 401, and 502 error payloads via ApiError', async () => {
    for (const status of [400, 401, 502]) {
      const body = JSON.stringify({
        target: 'llm',
        ok: false,
        checked_at: '2026-12-14T08:00:00Z',
        message: status === 400 ? '配置未完成' : status === 401 ? '鉴权失败' : '连接测试失败',
        details: null,
        error: `error status ${status}`,
      });
      stubFetchPlainOnce(body, { status });

      await expect(testIntegrationConnection('llm')).rejects.toMatchObject({
        status,
        body,
      });
    }
  });
});

describe('library workbench API', () => {
  test('listLibraryItems serializes filters, sort, and pagination cleanly', async () => {
    const fetchMock = stubFetchOnce({
      items: [],
      total: 0,
      page: 2,
      page_size: 48,
      total_pages: 1,
      categories: ['电影', '剧集'],
      summary: {
        total_items: 0,
        movie_count: 0,
        tv_count: 0,
        shadowed_item_count: 0,
        orphaned_item_count: 0,
        shadowed_file_count: 0,
        orphaned_file_count: 0,
      },
    });

    await listLibraryItems({
      q: '盗梦',
      media_type: 'movie',
      category: '电影',
      drive_id: 'pan123-main',
      anomaly: 'shadowed',
      sort: 'size_desc',
      page: 2,
      page_size: 48,
    });

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe(
      '/api/library/items?q=%E7%9B%97%E6%A2%A6&media_type=movie&category=%E7%94%B5%E5%BD%B1&drive_id=pan123-main&anomaly=shadowed&sort=size_desc&page=2&page_size=48',
    );
  });

  test('getLibraryItemDetail and granular delete endpoints call expected routes', async () => {
    const detailMock = stubFetchOnce({ media_item_id: 42 });
    await expect(getLibraryItemDetail(42)).resolves.toEqual({ media_item_id: 42 });
    expect(detailMock.mock.calls[0][0]).toBe('/api/library/items/42');

    const delItemMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', delItemMock);
    await deleteLibraryItem(42);
    expect(delItemMock.mock.calls[0]).toMatchObject(['/api/library/items/42', { method: 'DELETE' }]);

    const delSeasonMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', delSeasonMock);
    await deleteLibrarySeason(42, 1);
    expect(delSeasonMock.mock.calls[0]).toMatchObject([
      '/api/library/items/42/seasons/1',
      { method: 'DELETE' },
    ]);

    const delEpisodeMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', delEpisodeMock);
    await deleteLibraryEpisode(42, 1, 3);
    expect(delEpisodeMock.mock.calls[0]).toMatchObject([
      '/api/library/items/42/seasons/1/episodes/3',
      { method: 'DELETE' },
    ]);
  });

  test('anomalies cleanup and playback probe call expected routes and payloads', async () => {
    const fetchMock = stubFetchOnce({ shadowed_files: [], orphaned_files: [] });
    await expect(getLibraryAnomalies()).resolves.toEqual({
      shadowed_files: [],
      orphaned_files: [],
    });
    expect(fetchMock.mock.calls[0][0]).toBe('/api/library/anomalies');

    const orphanMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', orphanMock);
    await cleanupOrphanDriveFile(99, true);
    expect(orphanMock.mock.calls[0][0]).toBe('/api/library/anomalies/orphans/99/cleanup');
    expect(JSON.parse(String(orphanMock.mock.calls[0][1]?.body))).toEqual({ db_only: true });

    const shadowMock = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', shadowMock);
    await deleteShadowedDriveFile(88);
    expect(shadowMock.mock.calls[0]).toMatchObject([
      '/api/library/anomalies/shadowed/88',
      { method: 'DELETE' },
    ]);

    const probeResult = {
      library_file_id: 7,
      ok: true,
      http_status: 302,
      latency_ms: 18,
      drive_id: 'pan115-main',
      drive_name: '115 主盘',
      redacted_url: 'https://cdn.example/video.mkv?token=***',
      error: null,
    };
    const probeMock = stubFetchOnce(probeResult);
    await expect(probeLibraryFile(7, 'Infuse/7.0')).resolves.toEqual(probeResult);
    expect(probeMock.mock.calls[0][0]).toBe('/api/library/files/7/probe');
    expect(JSON.parse(String(probeMock.mock.calls[0][1]?.body))).toEqual({
      user_agent: 'Infuse/7.0',
    });
  });
});
