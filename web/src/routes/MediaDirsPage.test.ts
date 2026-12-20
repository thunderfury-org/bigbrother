// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type {
  CatalogPage,
  DriveConfigView,
  LibraryAnomaliesView,
  LibrarySyncStatus,
  MediaDirPage,
  MediaItemDetailView,
} from '../lib/api';
import MediaDirsPage from './MediaDirsPage.svelte';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

const SAMPLE_DRIVES: DriveConfigView[] = [
  {
    id: 'pan123-main',
    name: '主 123 网盘',
    provider: 'pan123',
    enabled: true,
    priority: 200,
    remote_path: '/Media',
    username: 'u',
    password: { configured: true, preview: null },
    auth_server_base_url: 'https://api.oplist.org',
  },
  {
    id: 'quark-main',
    name: '夸克影音库',
    provider: 'quark',
    enabled: true,
    priority: 100,
    remote_path: '/QuarkMedia',
    cookie: { configured: true, preview: 'ck...1111' },
    refresh_token: { configured: true, preview: 'rt...2222' },
    device_id: 'dev-1',
    tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
  },
];

const SAMPLE_SYNC_WITH_CONFLICTS: LibrarySyncStatus = {
  status: 'succeeded',
  started_at: '2026-12-15T10:00:00Z',
  finished_at: '2026-12-15T10:01:00Z',
  target_drive_id: null,
  created: 12,
  modified: 3,
  deleted: 1,
  unchanged: 40,
  skipped_unmatched: 2,
  conflict_count: 1,
  shadowed_count: 1,
  orphan_count: 1,
  conflicts: [
    {
      media_type: 'tv',
      tmdb_id: 1399,
      season_number: 1,
      episode_number: 2,
      file_role: 'video',
      winner_drive_id: 'pan123-main',
      winner_logical_rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}/Season 01/S01E02.strm',
      winner_size: 4294967296,
      candidates: [
        {
          drive_id: 'pan123-main',
          drive_name: '主 123 网盘',
          drive_priority: 200,
          remote_path: '/Media/权力的游戏/S01E02.mkv',
          size: 4294967296,
        },
        {
          drive_id: 'quark-main',
          drive_name: '夸克影音库',
          drive_priority: 100,
          remote_path: '/QuarkMedia/GOT/S01E02.mp4',
          size: 2147483648,
        },
      ],
    },
  ],
  drives: [
    {
      drive_id: 'pan123-main',
      drive_name: '主 123 网盘',
      provider: 'pan123',
      priority: 200,
      status: 'succeeded',
      scanned_files: 48,
      scanned_dirs: 12,
      upserted_files: 10,
      pruned_files: 1,
      error: null,
    },
    {
      drive_id: 'quark-main',
      drive_name: '夸克影音库',
      provider: 'quark',
      priority: 100,
      status: 'failed',
      scanned_files: 8,
      scanned_dirs: 2,
      upserted_files: 5,
      pruned_files: 0,
      error: 'quark cookie expired',
    },
  ],
};

const IDLE_SYNC: LibrarySyncStatus = {
  status: 'idle',
  started_at: null,
  finished_at: null,
  created: 0,
  modified: 0,
  deleted: 0,
  unchanged: 0,
  conflict_count: 0,
  shadowed_count: 0,
  orphan_count: 0,
  conflicts: [],
  drives: [
    {
      drive_id: 'pan123-main',
      drive_name: '主 123 网盘',
      provider: 'pan123',
      priority: 200,
      status: 'idle',
      scanned_files: 0,
      scanned_dirs: 0,
      upserted_files: 0,
      pruned_files: 0,
      error: null,
    },
    {
      drive_id: 'quark-main',
      drive_name: '夸克影音库',
      provider: 'quark',
      priority: 100,
      status: 'idle',
      scanned_files: 0,
      scanned_dirs: 0,
      upserted_files: 0,
      pruned_files: 0,
      error: null,
    },
  ],
};

const SAMPLE_CATALOG: CatalogPage = {
  items: [
    {
      media_item_id: 42,
      media_type: 'movie',
      tmdb_id: 27205,
      title: '盗梦空间',
      original_title: 'Inception',
      year: '2010',
      category: '电影',
      subcategory: null,
      library_dir_rel_path: '电影/盗梦空间 (2010) {tmdb-27205}',
      drives: [
        { drive_id: 'pan123-main', drive_name: '主 123 网盘', provider: 'pan123' },
        { drive_id: 'quark-main', drive_name: '夸克影音库', provider: 'quark' },
      ],
      library_file_count: 2,
      season_count: 0,
      episode_count: 0,
      total_size: 4294967296,
      resolutions: ['2160p'],
      video_codecs: ['HEVC'],
      hdr_formats: ['DV'],
      shadowed_count: 1,
      orphaned_count: 0,
      updated_at: '2026-12-15T10:00:00Z',
    },
    {
      media_item_id: 99,
      media_type: 'tv',
      tmdb_id: 1399,
      title: '权力的游戏',
      original_title: 'Game of Thrones',
      year: '2011',
      category: '剧集',
      subcategory: null,
      library_dir_rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}',
      drives: [{ drive_id: 'pan123-main', drive_name: '主 123 网盘', provider: 'pan123' }],
      library_file_count: 2,
      season_count: 1,
      episode_count: 2,
      total_size: 6442450944,
      resolutions: ['1080p'],
      video_codecs: ['H264'],
      hdr_formats: [],
      shadowed_count: 0,
      orphaned_count: 1,
      updated_at: '2026-12-14T10:00:00Z',
    },
  ],
  total: 2,
  page: 1,
  page_size: 24,
  total_pages: 1,
  categories: ['电影', '剧集'],
  summary: {
    total_items: 2,
    movie_count: 1,
    tv_count: 1,
    shadowed_item_count: 1,
    orphaned_item_count: 1,
    shadowed_file_count: 1,
    orphaned_file_count: 1,
  },
};

const TV_DETAIL: MediaItemDetailView = {
  media_item_id: 99,
  media_type: 'tv',
  tmdb_id: 1399,
  title: '权力的游戏',
  original_title: 'Game of Thrones',
  year: '2011',
  category: '剧集',
  subcategory: null,
  library_dir_rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}',
  created_at: '2026-12-01T00:00:00Z',
  updated_at: '2026-12-14T10:00:00Z',
  drives: [{ drive_id: 'pan123-main', drive_name: '主 123 网盘', provider: 'pan123' }],
  total_size: 6442450944,
  movie_files: [],
  seasons: [
    {
      id: 701,
      season_number: 1,
      rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}/Season 01',
      episodes: [
        {
          id: 801,
          season_number: 1,
          episode_number: 1,
          second_episode_number: null,
          files: [
            {
              library_file_id: 9001,
              file_role: 'video',
              subtitle_lang: null,
              file_name: 'S01E01.mkv',
              logical_rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}/Season 01/S01E01.mkv',
              strm_rel_path: '剧集/权力的游戏 (2011) {tmdb-1399}/Season 01/S01E01.strm',
              playback_url: 'http://127.0.0.1:3100/d?media_file_id=9001',
              extension: 'mkv',
              size: 3221225472,
              resolution: '1080p',
              quality: 'WEB-DL',
              video_codec: 'H264',
              audio_codec: 'AAC',
              hdr: null,
              release_group: null,
              drive_file_id: 5001,
              drive_id: 'pan123-main',
              drive_name: '主 123 网盘',
              provider: 'pan123',
              remote_file_id: 'rf-5001',
              remote_path: '/Media/权力的游戏/S01E01.mkv',
              sync_state: 'active',
              shadowed_files: [
                {
                  drive_file_id: 5099,
                  drive_id: 'quark-main',
                  drive_name: '夸克影音库',
                  provider: 'quark',
                  remote_file_id: 'rf-5099',
                  remote_path: '/QuarkMedia/GOT/S01E01.mp4',
                  file_name: 'S01E01.mp4',
                  size: 1610612736,
                  updated_at: '2026-12-14T10:00:00Z',
                  winner_library_file_id: 9001,
                  winner_drive_id: 'pan123-main',
                  winner_drive_name: '主 123 网盘',
                  winner_remote_path: '/Media/权力的游戏/S01E01.mkv',
                  winner_size: 3221225472,
                  media_item_id: 99,
                  media_type: 'tv',
                  tmdb_id: 1399,
                  media_title: '权力的游戏',
                  season_number: 1,
                  episode_number: 1,
                  file_role: 'video',
                },
              ],
            },
          ],
        },
      ],
    },
  ],
  orphaned_files: [
    {
      drive_file_id: 6001,
      drive_id: 'pan123-main',
      drive_name: '主 123 网盘',
      provider: 'pan123',
      remote_file_id: 'rf-6001',
      remote_path: '/Media/权力的游戏/Special.Featurette.mkv',
      file_name: 'Special.Featurette.mkv',
      size: 204800,
      orphaned_reason: 'unrecognized_episode_naming',
      updated_at: '2026-12-14T10:00:00Z',
      media_item_id: 99,
      media_type: 'tv',
      tmdb_id: 1399,
      media_title: '权力的游戏',
      season_number: null,
      episode_number: null,
    },
  ],
};

const SAMPLE_ANOMALIES: LibraryAnomaliesView = {
  shadowed_files: TV_DETAIL.seasons[0].episodes[0].files[0].shadowed_files,
  orphaned_files: TV_DETAIL.orphaned_files,
};

const ROOT_DIRS: MediaDirPage = {
  items: [
    {
      dir_id: 'folder-movie',
      display_name: '电影',
      deletable: false,
      drive_ids: ['pan123-main', 'quark-main'],
      drives: [
        { drive_id: 'pan123-main', drive_name: '主 123 网盘', provider: 'pan123' },
        { drive_id: 'quark-main', drive_name: '夸克影音库', provider: 'quark' },
      ],
    },
  ],
};

const TREE_MOVIE_ITEMS: MediaDirPage = {
  items: [
    {
      dir_id: '42',
      display_name: '盗梦空间 (2010)',
      deletable: true,
      relative_path: '电影/盗梦空间 (2010) {tmdb-27205}',
      media_item_id: 42,
      media_type: 'movie',
      tmdb_id: 27205,
      title: '盗梦空间',
      year: '2010',
      library_file_count: 2,
      drive_ids: ['pan123-main', 'quark-main'],
      drives: [
        { drive_id: 'pan123-main', drive_name: '主 123 网盘', provider: 'pan123' },
        { drive_id: 'quark-main', drive_name: '夸克影音库', provider: 'quark' },
      ],
    },
  ],
};

describe('MediaDirsPage redesigned workbench UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  test('renders multi-drive sync strip with separated STRM metrics and triggers full & per-drive sync', async () => {
    const syncRequests: Array<string | undefined> = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/library/sync' && method === 'GET') {
        return jsonResponse(SAMPLE_SYNC_WITH_CONFLICTS);
      }
      if (url === '/api/drives' && method === 'GET') {
        return jsonResponse({ drives: SAMPLE_DRIVES });
      }
      if (url === '/api/library/items' && method === 'GET') {
        return jsonResponse(SAMPLE_CATALOG);
      }
      if (url === '/api/library/sync' && method === 'POST') {
        const body = init?.body ? (JSON.parse(String(init.body)) as { drive_id?: string }) : {};
        syncRequests.push(body.drive_id);
        return jsonResponse(
          {
            ...SAMPLE_SYNC_WITH_CONFLICTS,
            status: 'succeeded',
            target_drive_id: body.drive_id ?? null,
          },
          202,
        );
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(MediaDirsPage);

    expect(screen.getByRole('heading', { name: /媒体库/ })).toBeTruthy();

    // Multi-drive status strip renders all drives and separated metrics
    const syncPanel = await screen.findByRole('region', { name: '多网盘同步状态' });
    expect(within(syncPanel).getByText('主 123 网盘')).toBeTruthy();
    expect(within(syncPanel).getByText('夸克影音库')).toBeTruthy();
    expect(within(syncPanel).getByText('quark cookie expired')).toBeTruthy();
    expect(within(syncPanel).getByText(/扫描 48 文件/)).toBeTruthy();
    expect(within(syncPanel).getByText(/新建 12 · 更新 3 · 删除 1 · 未变化 40/)).toBeTruthy();

    // Conflict strip preserves safety messaging and anomaly governance CTA
    const conflictSection = await screen.findByRole('region', { name: '跨网盘重复文件冲突' });
    expect(conflictSection.textContent).toContain('1 处跨网盘重复文件冲突');
    expect(conflictSection.textContent).toContain('不会自动删除远程网盘中的重复文件');
    expect(within(conflictSection).getByRole('button', { name: '查看异常治理' })).toBeTruthy();

    // Trigger per-drive sync
    const quarkRow = within(syncPanel).getByTestId('sync-drive-quark-main');
    await fireEvent.click(within(quarkRow).getByRole('button', { name: '仅同步此盘' }));
    await waitFor(() => {
      expect(syncRequests).toContain('quark-main');
    });

    // Trigger full sync
    await fireEvent.click(screen.getByRole('button', { name: '同步本地库' }));
    await fireEvent.click(await screen.findByRole('button', { name: '确认同步' }));
    await waitFor(() => {
      expect(syncRequests).toEqual(['quark-main', undefined]);
    });
  });

  test('supports catalog filters, inspector drawer with 302 probe, granular episode delete, and shadowed cleanup', async () => {
    const requests: string[] = [];
    const probePayloads: unknown[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      requests.push(`${method} ${url}`);

      if (url === '/api/library/sync' && method === 'GET') {
        return jsonResponse(IDLE_SYNC);
      }
      if (url === '/api/drives' && method === 'GET') {
        return jsonResponse({ drives: SAMPLE_DRIVES });
      }
      if (url.startsWith('/api/library/items?') && method === 'GET') {
        return jsonResponse({
          ...SAMPLE_CATALOG,
          items: SAMPLE_CATALOG.items.filter((i) => i.media_type === 'tv'),
          total: 1,
        });
      }
      if (url === '/api/library/items' && method === 'GET') {
        return jsonResponse(SAMPLE_CATALOG);
      }
      if (url === '/api/library/items/99' && method === 'GET') {
        return jsonResponse(TV_DETAIL);
      }
      if (url === '/api/library/files/9001/probe' && method === 'POST') {
        const body = init?.body ? JSON.parse(String(init.body)) : {};
        probePayloads.push(body);
        return jsonResponse({
          library_file_id: 9001,
          ok: true,
          http_status: 302,
          latency_ms: 21,
          drive_id: 'pan123-main',
          drive_name: '主 123 网盘',
          redacted_url: 'https://cdn.example/s01e01.mkv?auth_key=***',
          error: null,
        });
      }
      if (url === '/api/library/anomalies/shadowed/5099' && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url === '/api/library/items/99/seasons/1/episodes/1' && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(MediaDirsPage);

    await screen.findByText('盗梦空间 (2010)');
    await screen.findByText('权力的游戏 (2011)');

    // Filter by media_type=tv
    const typeSelect = screen.getByLabelText('媒体类型筛选');
    await fireEvent.change(typeSelect, { target: { value: 'tv' } });
    await waitFor(() => {
      expect(requests).toContain('GET /api/library/items?media_type=tv');
    });

    // Open inspector drawer on 权力的游戏
    const tvRow = await screen.findByTestId('catalog-row-99');
    await fireEvent.click(within(tvRow).getByRole('button', { name: '查看详情' }));

    const drawer = await screen.findByRole('dialog', { name: '媒体详情检查器' });
    expect(within(drawer).getByText('TMDB #1399')).toBeTruthy();
    expect(within(drawer).getByText('第 1 季')).toBeTruthy();
    expect(within(drawer).getByText('S01E01')).toBeTruthy();
    expect(within(drawer).getByText(/Special\.Featurette\.mkv/)).toBeTruthy();

    // Run 302 playback probe with Infuse UA
    const uaSelect = within(drawer).getByLabelText('探测客户端');
    await fireEvent.change(uaSelect, { target: { value: 'Infuse/7.0' } });
    await fireEvent.click(within(drawer).getByRole('button', { name: '302 播放探测' }));

    await waitFor(() => {
      expect(probePayloads).toEqual([{ user_agent: 'Infuse/7.0' }]);
      expect(within(drawer).getByText('状态 302')).toBeTruthy();
      expect(within(drawer).getByText(/https:\/\/cdn\.example\/s01e01\.mkv\?auth_key=\*\*\*/)).toBeTruthy();
    });

    // Clean shadowed copy inside inspector with confirm
    await fireEvent.click(within(drawer).getByRole('button', { name: '清理重复文件' }));
    await fireEvent.click(within(drawer).getByRole('button', { name: '确认清理' }));
    await waitFor(() => {
      expect(requests).toContain('DELETE /api/library/anomalies/shadowed/5099');
    });

    // Delete single episode with confirm (wait for background detail reload to settle)
    await waitFor(() => {
      expect(requests.filter((r) => r === 'GET /api/library/items/99').length).toBeGreaterThanOrEqual(2);
    });
    const epBlock = await within(drawer).findByTestId('inspector-episode-1-1');
    await fireEvent.click(within(epBlock).getByRole('button', { name: '删除单集' }));
    const confirmEpBtn = await within(epBlock).findByRole('button', { name: '确认删集' });
    await fireEvent.click(confirmEpBtn);
    await waitFor(() => {
      expect(requests).toContain('DELETE /api/library/items/99/seasons/1/episodes/1');
    });
  });

  test('opens anomalies governance modal, cleans orphan file, and navigates to inspector', async () => {
    const cleanupBodies: unknown[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/library/sync' && method === 'GET') {
        return jsonResponse(SAMPLE_SYNC_WITH_CONFLICTS);
      }
      if (url === '/api/drives' && method === 'GET') {
        return jsonResponse({ drives: SAMPLE_DRIVES });
      }
      if (url === '/api/library/items' && method === 'GET') {
        return jsonResponse(SAMPLE_CATALOG);
      }
      if (url === '/api/library/anomalies' && method === 'GET') {
        return jsonResponse(SAMPLE_ANOMALIES);
      }
      if (url === '/api/library/anomalies/orphans/6001/cleanup' && method === 'POST') {
        cleanupBodies.push(JSON.parse(String(init?.body)));
        return new Response(null, { status: 204 });
      }
      if (url === '/api/library/items/99' && method === 'GET') {
        return jsonResponse(TV_DETAIL);
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(MediaDirsPage);

    await screen.findByText('盗梦空间 (2010)');
    await fireEvent.click(screen.getByRole('button', { name: '查看异常治理' }));

    const modal = await screen.findByRole('dialog', { name: '媒体库异常治理' });
    expect(within(modal).getByText('/QuarkMedia/GOT/S01E01.mp4')).toBeTruthy();

    // Switch to orphans tab and clean db-only
    await fireEvent.click(within(modal).getByRole('tab', { name: /孤立异常文件/ }));
    const orphanCard = await within(modal).findByTestId('anomaly-orphan-6001');
    await fireEvent.click(within(orphanCard).getByRole('button', { name: '仅清理记录' }));
    await fireEvent.click(within(orphanCard).getByRole('button', { name: '确认仅清理记录' }));
    await waitFor(() => {
      expect(cleanupBodies).toEqual([{ db_only: true }]);
    });

    // Jump to item inspector from modal
    const refreshedOrphanCard = await within(modal).findByTestId('anomaly-orphan-6001');
    await fireEvent.click(within(refreshedOrphanCard).getByRole('button', { name: '查看详情' }));
    await screen.findByRole('dialog', { name: '媒体详情检查器' });
  });

  test('switches to Folder Tree view and keeps legacy /api/media-dirs browse, search, and delete compatible', async () => {
    const deletePayloads: unknown[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/library/sync' && method === 'GET') {
        return jsonResponse(IDLE_SYNC);
      }
      if (url === '/api/drives' && method === 'GET') {
        return jsonResponse({ drives: SAMPLE_DRIVES });
      }
      if (url === '/api/library/items' && method === 'GET') {
        return jsonResponse(SAMPLE_CATALOG);
      }
      if (url === '/api/media-dirs' && method === 'GET') {
        return jsonResponse(ROOT_DIRS);
      }
      if (url === '/api/media-dirs?q=%E7%9B%97%E6%A2%A6' && method === 'GET') {
        return jsonResponse(TREE_MOVIE_ITEMS);
      }
      if (url === '/api/media-dirs/delete' && method === 'POST') {
        deletePayloads.push(JSON.parse(String(init?.body)));
        return new Response(null, { status: 204 });
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(MediaDirsPage);

    await screen.findByText('盗梦空间 (2010)');
    await fireEvent.click(screen.getByRole('button', { name: '目录树' }));

    await screen.findByText('电影');
    const searchInput = screen.getByPlaceholderText('输入媒体目录名称搜索…');
    await fireEvent.input(searchInput, { target: { value: '盗梦' } });
    await fireEvent.click(screen.getByRole('button', { name: '搜索' }));

    await screen.findByText('盗梦空间 (2010)');
    expect(screen.getByText('2 个本地文件')).toBeTruthy();

    await fireEvent.click(screen.getByRole('checkbox', { name: '选择媒体目录' }));
    await fireEvent.click(screen.getByRole('button', { name: /删除选中/ }));

    const confirmDialog = await screen.findByRole('alertdialog');
    expect(confirmDialog.textContent).toContain('主 123 网盘');
    expect(confirmDialog.textContent).toContain('夸克影音库');

    await fireEvent.click(within(confirmDialog).getByRole('button', { name: '确认删除' }));
    await waitFor(() => {
      expect(deletePayloads).toEqual([
        {
          items: [
            {
              dir_id: '42',
              relative_path: '电影/盗梦空间 (2010) {tmdb-27205}',
              media_item_id: 42,
              media_type: 'movie',
              tmdb_id: 27205,
            },
          ],
        },
      ]);
    });
  });
});
