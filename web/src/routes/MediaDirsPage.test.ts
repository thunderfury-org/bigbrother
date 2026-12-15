// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import type { DriveConfigView, LibrarySyncStatus, MediaDirPage } from '../lib/api';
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
      priority: 200,
      status: 'succeeded',
      scanned_files: 48,
      upserted_files: 10,
      pruned_files: 1,
      error: null,
    },
    {
      drive_id: 'quark-main',
      drive_name: '夸克影音库',
      priority: 100,
      status: 'failed',
      scanned_files: 8,
      upserted_files: 5,
      pruned_files: 0,
      error: 'quark cookie expired',
    },
  ],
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

const MOVIE_ITEMS: MediaDirPage = {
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

describe('MediaDirsPage multi-drive sync, conflicts, and deletion UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.restoreAllMocks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  test('renders per-drive sync outcomes, cross-drive duplicate conflict warnings, and triggers full & per-drive sync', async () => {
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
      if (url === '/api/media-dirs' && method === 'GET') {
        return jsonResponse(ROOT_DIRS);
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

    // Per-drive sync results section
    const syncPanel = await screen.findByRole('region', { name: '多网盘同步状态' });
    expect(within(syncPanel).getByText('主 123 网盘')).toBeTruthy();
    expect(within(syncPanel).getByText('夸克影音库')).toBeTruthy();
    expect(within(syncPanel).getByText('quark cookie expired')).toBeTruthy();
    expect(within(syncPanel).getByText(/48/)).toBeTruthy();

    // Cross-drive conflict warning box emphasizes no automatic remote deletion
    const conflictSection = await screen.findByRole('region', { name: '跨网盘重复文件冲突' });
    expect(conflictSection.textContent).toContain('1 处跨网盘重复文件冲突');
    expect(conflictSection.textContent).toContain('不会自动删除远程网盘中的重复文件');
    expect(conflictSection.textContent).toContain('S01E02');
    expect(conflictSection.textContent).toContain('/QuarkMedia/GOT/S01E02.mp4');

    // Trigger per-drive sync on quark-main directly from outcome row
    const quarkRow = within(syncPanel).getByTestId('sync-drive-quark-main');
    await fireEvent.click(within(quarkRow).getByRole('button', { name: '仅同步此盘' }));
    await waitFor(() => {
      expect(syncRequests).toContain('quark-main');
    });

    // Trigger full sync via top button + confirmation
    await fireEvent.click(screen.getByRole('button', { name: '同步本地库' }));
    await fireEvent.click(await screen.findByRole('button', { name: '确认同步' }));
    await waitFor(() => {
      expect(syncRequests).toEqual(['quark-main', undefined]);
    });
  });

  test('displays drive badges across browse/search and sends DB-backed multi-drive delete payload with affected drives confirmation', async () => {
    const deletePayloads: unknown[] = [];

    globalThis.fetch = vi.fn(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url === '/api/library/sync' && method === 'GET') {
        return jsonResponse({
          status: 'idle',
          started_at: null,
          finished_at: null,
          created: 0,
          modified: 0,
          deleted: 0,
          unchanged: 0,
          conflict_count: 0,
          conflicts: [],
          drives: [],
        });
      }
      if (url === '/api/drives' && method === 'GET') {
        return jsonResponse({ drives: SAMPLE_DRIVES });
      }
      if (url === '/api/media-dirs' && method === 'GET') {
        return jsonResponse(ROOT_DIRS);
      }
      if (url === '/api/media-dirs?q=%E7%9B%97%E6%A2%A6' && method === 'GET') {
        return jsonResponse(MOVIE_ITEMS);
      }
      if (url === '/api/media-dirs/delete' && method === 'POST') {
        deletePayloads.push(JSON.parse(String(init?.body)));
        return new Response(null, { status: 204 });
      }
      throw new Error(`unexpected fetch: ${method} ${url}`);
    }) as typeof fetch;

    render(MediaDirsPage);

    // Root folder shows multi-drive badges
    await screen.findByText('电影');
    expect(screen.getByText('主 123 网盘 · 123 云盘')).toBeTruthy();
    expect(screen.getByText('夸克影音库 · 夸克网盘')).toBeTruthy();

    // Search media entry
    const searchInput = screen.getByPlaceholderText('输入媒体目录名称搜索…');
    await fireEvent.input(searchInput, { target: { value: '盗梦' } });
    await fireEvent.click(screen.getByRole('button', { name: '搜索' }));

    await screen.findByText('盗梦空间 (2010)');
    expect(screen.getByText('2 个本地文件')).toBeTruthy();

    // Select and open delete confirmation showing affected drives
    await fireEvent.click(screen.getByRole('checkbox', { name: '选择媒体目录' }));
    await fireEvent.click(screen.getByRole('button', { name: /删除选中/ }));

    const confirmRegion = await screen.findByRole('region', { name: '确认删除媒体' });
    expect(confirmRegion.textContent).toContain('盗梦空间 (2010)');
    expect(confirmRegion.textContent).toContain('主 123 网盘');
    expect(confirmRegion.textContent).toContain('夸克影音库');

    await fireEvent.click(within(confirmRegion).getByRole('button', { name: '确认删除' }));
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
