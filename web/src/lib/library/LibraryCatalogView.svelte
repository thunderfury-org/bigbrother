<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import CheckSquare from '@lucide/svelte/icons/check-square';
  import Clapperboard from '@lucide/svelte/icons/clapperboard';
  import Search from '@lucide/svelte/icons/search';
  import Square from '@lucide/svelte/icons/square';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import {
    ApiError,
    deleteLibraryItem,
    type CatalogAnomalyFilter,
    type CatalogItemSummary,
    type CatalogPage,
    type CatalogQueryParams,
    type CatalogSort,
    type DriveConfigView,
  } from '../api';
  import { formatSize } from '../importDisplay';
  import { formatDriveBadge, formatMediaTypeLabel } from '../mediaDisplay';
  import { sortDrivesForDisplay } from '../settingsState';
  import Skeleton from '../Skeleton.svelte';
  import { toasts } from '../toast.svelte';

  interface Props {
    catalog: CatalogPage | null;
    loading: boolean;
    configuredDrives: DriveConfigView[];
    query: CatalogQueryParams;
    onQueryChange: (patch: Partial<CatalogQueryParams>) => void;
    onResetQuery: () => void;
    onInspectItem: (mediaItemId: number) => void;
    onOpenAnomalies: (tab: 'shadowed' | 'orphans') => void;
    onDeleted: () => Promise<void> | void;
  }

  let {
    catalog,
    loading,
    configuredDrives,
    query,
    onQueryChange,
    onResetQuery,
    onInspectItem,
    onOpenAnomalies,
    onDeleted,
  }: Props = $props();

  let searchInput = $state('');
  let selected = $state(new Map<number, CatalogItemSummary>());
  let confirming = $state(false);
  let deleting = $state(false);

  $effect(() => {
    searchInput = query.q ?? '';
  });

  const items = $derived(catalog?.items ?? []);
  const categories = $derived(catalog?.categories ?? []);
  const summary = $derived(catalog?.summary ?? null);
  const enabledDrives = $derived(sortDrivesForDisplay(configuredDrives).filter((d) => d.enabled));
  const selectedEntries = $derived(Array.from(selected.values()));

  function clearSelection() {
    selected = new Map();
    confirming = false;
  }

  function toggleSelect(item: CatalogItemSummary) {
    const next = new Map(selected);
    if (next.has(item.media_item_id)) {
      next.delete(item.media_item_id);
    } else {
      next.set(item.media_item_id, item);
    }
    selected = next;
    confirming = false;
  }

  function selectAll() {
    selected = new Map(items.map((item) => [item.media_item_id, item]));
    confirming = false;
  }

  function submitSearch() {
    clearSelection();
    onQueryChange({ q: searchInput.trim(), page: 1 });
  }

  function resetAll() {
    searchInput = '';
    clearSelection();
    onResetQuery();
  }

  async function confirmBatchDelete() {
    if (selectedEntries.length === 0 || deleting) return;
    deleting = true;
    let deletedCount = 0;
    const errors: string[] = [];
    for (const entry of selectedEntries) {
      try {
        await deleteLibraryItem(entry.media_item_id);
        deletedCount += 1;
      } catch (err) {
        const msg = err instanceof ApiError ? err.body : String(err);
        errors.push(`${entry.title}: ${msg}`);
      }
    }
    deleting = false;
    clearSelection();
    if (deletedCount > 0) {
      toasts.success(`已删除 ${deletedCount} 个媒体条目及其关联文件`);
    }
    if (errors.length > 0) {
      toasts.error(`部分删除失败：${errors.join('；')}`);
    }
    await onDeleted();
  }
</script>

{#if summary}
  <div class="catalog-kpi-strip" aria-label="媒体库概览统计">
    <div class="kpi-pill">
      <span class="kpi-label">媒体条目</span>
      <strong class="kpi-val mono">{summary.total_items}</strong>
      <span class="kpi-sub">电影 {summary.movie_count} · 剧集 {summary.tv_count}</span>
    </div>
    <button
      type="button"
      class="kpi-pill kpi-button"
      class:is-warn={summary.shadowed_file_count > 0}
      onclick={() => onOpenAnomalies('shadowed')}
    >
      <span class="kpi-label">跨网盘重复</span>
      <strong class="kpi-val mono">{summary.shadowed_file_count}</strong>
      <span class="kpi-sub">{summary.shadowed_item_count} 部含多盘副本</span>
    </button>
    <button
      type="button"
      class="kpi-pill kpi-button"
      class:is-danger={summary.orphaned_file_count > 0}
      onclick={() => onOpenAnomalies('orphans')}
    >
      <span class="kpi-label">孤立异常文件</span>
      <strong class="kpi-val mono">{summary.orphaned_file_count}</strong>
      <span class="kpi-sub">{summary.orphaned_item_count} 部关联未映射</span>
    </button>
  </div>
{/if}

<form
  class="toolbar catalog-toolbar"
  onsubmit={(e) => {
    e.preventDefault();
    submitSearch();
  }}
>
  <div class="search-wrap">
    <Search class="search-icon" size={16} />
    <input
      type="text"
      bind:value={searchInput}
      placeholder="搜索片名、原名或 TMDB 编号…"
      class="input"
    />
  </div>

  <select
    class="select"
    aria-label="媒体类型筛选"
    value={query.media_type ?? ''}
    onchange={(e) => {
      clearSelection();
      onQueryChange({
        media_type: (e.currentTarget as HTMLSelectElement).value as '' | 'movie' | 'tv',
        page: 1,
      });
    }}
  >
    <option value="">全部类型</option>
    <option value="movie">电影</option>
    <option value="tv">剧集</option>
  </select>

  {#if categories.length > 0}
    <select
      class="select"
      aria-label="分类筛选"
      value={query.category ?? ''}
      onchange={(e) => {
        clearSelection();
        onQueryChange({ category: (e.currentTarget as HTMLSelectElement).value, page: 1 });
      }}
    >
      <option value="">全部分类</option>
      {#each categories as cat (cat)}
        <option value={cat}>{cat}</option>
      {/each}
    </select>
  {/if}

  {#if enabledDrives.length > 0}
    <select
      class="select"
      aria-label="网盘筛选"
      value={query.drive_id ?? ''}
      onchange={(e) => {
        clearSelection();
        onQueryChange({ drive_id: (e.currentTarget as HTMLSelectElement).value, page: 1 });
      }}
    >
      <option value="">全部网盘</option>
      {#each enabledDrives as drive (drive.id)}
        <option value={drive.id}>{drive.name || drive.id}</option>
      {/each}
    </select>
  {/if}

  <select
    class="select"
    aria-label="异常状态筛选"
    value={query.anomaly ?? 'all'}
    onchange={(e) => {
      clearSelection();
      onQueryChange({
        anomaly: (e.currentTarget as HTMLSelectElement).value as CatalogAnomalyFilter,
        page: 1,
      });
    }}
  >
    <option value="all">全部状态</option>
    <option value="any">仅看有异常</option>
    <option value="shadowed">存在重复源</option>
    <option value="orphaned">存在孤立文件</option>
  </select>

  <select
    class="select"
    aria-label="排序方式"
    value={query.sort ?? 'updated_desc'}
    onchange={(e) => {
      clearSelection();
      onQueryChange({ sort: (e.currentTarget as HTMLSelectElement).value as CatalogSort, page: 1 });
    }}
  >
    <option value="updated_desc">最近更新</option>
    <option value="title_asc">名称排序</option>
    <option value="year_desc">年份从新到旧</option>
    <option value="size_desc">体积从大到小</option>
    <option value="files_desc">文件数最多</option>
  </select>

  <button type="submit" class="btn btn-primary">
    <Search size={15} />
    <span>搜索</span>
  </button>
  <button type="button" onclick={resetAll} class="btn btn-ghost">重置</button>
</form>

{#if items.length > 0}
  <div class="work-band">
    <div class="work-band-left">
      <button type="button" onclick={selectAll} class="btn btn-ghost btn-sm">
        <CheckSquare size={13} />
        <span>全选当前页</span>
      </button>
      <button type="button" onclick={clearSelection} class="btn btn-ghost btn-sm">
        <Square size={13} />
        <span>取消</span>
      </button>
      <span class="work-count">{selected.size} 个媒体条目已选中</span>
    </div>
    <button
      type="button"
      onclick={() => {
        confirming = true;
      }}
      disabled={selected.size === 0 || deleting}
      class="btn btn-danger btn-sm"
    >
      <Trash2 size={13} />
      <span>删除选中 ({selected.size})</span>
    </button>
  </div>
{/if}

{#if confirming && selectedEntries.length > 0}
  <div
    class="panel"
    role="region"
    aria-label="确认删除编目媒体"
    style="border-color: rgba(244, 63, 94, 0.4); background: rgba(244, 63, 94, 0.05);"
  >
    <div class="panel-header">
      <h3 class="panel-title" style="color: #fb7185; display: flex; align-items: center; gap: 6px;">
        <AlertTriangle size={16} />
        <span>确认批量删除媒体条目</span>
      </h3>
    </div>
    <p class="confirm-copy">
      将从所列关联网盘中删除对应远程媒体目录或文件，并同步清理本地媒体数据库与 STRM/字幕文件：
    </p>
    <ul class="delete-confirm-list">
      {#each selectedEntries as entry (entry.media_item_id)}
        <li class="delete-confirm-item">
          <div class="delete-confirm-main">
            <strong>{entry.title}{entry.year ? ` (${entry.year})` : ''}</strong>
            <span class="mono cell-sub">{entry.library_dir_rel_path}</span>
          </div>
          {#if entry.drives.length > 0}
            <div class="drive-badges">
              {#each entry.drives as badge (badge.drive_id)}
                <span class="tag">{formatDriveBadge(badge)}</span>
              {/each}
            </div>
          {/if}
        </li>
      {/each}
    </ul>
    <div class="confirm-actions">
      <button
        type="button"
        class="btn btn-danger btn-sm"
        onclick={() => void confirmBatchDelete()}
        disabled={deleting}
      >
        <Trash2 size={13} />
        <span>{deleting ? '正在删除中…' : '确认删除'}</span>
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        onclick={() => {
          confirming = false;
        }}
        disabled={deleting}
      >
        取消
      </button>
    </div>
  </div>
{/if}

{#if loading}
  <div class="data-table-wrap" style="padding: 16px;">
    {#each Array(6) as _, i (i)}
      <div
        style="display: flex; gap: 16px; padding: 12px 0; border-bottom: 1px solid var(--color-bb-line);"
      >
        <Skeleton width="28px" height="20px" />
        <Skeleton width="240px" height="20px" />
        <Skeleton width="160px" height="20px" />
        <Skeleton width="140px" height="20px" />
      </div>
    {/each}
  </div>
{:else if items.length === 0}
  <div class="empty">没有符合当前筛选条件的媒体条目</div>
{:else}
  <div class="data-table-wrap">
    <table class="data-table catalog-table">
      <thead>
        <tr>
          <th class="col-check"></th>
          <th>媒体名称</th>
          <th>规格与分类</th>
          <th>规模</th>
          <th>所属网盘</th>
          <th>异常状态</th>
          <th class="col-action">操作</th>
        </tr>
      </thead>
      <tbody>
        {#each items as item (item.media_item_id)}
          <tr
            class:is-selected={selected.has(item.media_item_id)}
            data-testid={`catalog-row-${item.media_item_id}`}
          >
            <td class="col-check">
              <input
                type="checkbox"
                checked={selected.has(item.media_item_id)}
                onchange={() => toggleSelect(item)}
                aria-label={`选择 ${item.title}`}
              />
            </td>
            <td>
              <div class="cell-stack">
                <button
                  type="button"
                  class="name-button"
                  onclick={() => onInspectItem(item.media_item_id)}
                >
                  <Clapperboard size={15} class="text-amber-400 shrink-0" />
                  <span class="cell-title">
                    {item.title}{item.year ? ` (${item.year})` : ''}
                  </span>
                </button>
                <div class="catalog-sub-row">
                  {#if item.original_title && item.original_title !== item.title}
                    <span class="cell-sub">{item.original_title}</span>
                  {/if}
                  <span class="mono cell-sub">TMDB #{item.tmdb_id}</span>
                </div>
              </div>
            </td>
            <td>
              <div class="badge-group">
                <span
                  class="poster-badge is-static"
                  class:badge-movie={item.media_type === 'movie'}
                  class:badge-tv={item.media_type === 'tv'}
                >
                  {formatMediaTypeLabel(item.media_type)}
                </span>
                {#if item.category && item.category !== formatMediaTypeLabel(item.media_type)}
                  <span class="tag">{item.category}</span>
                {/if}
                {#each item.resolutions as res}
                  <span class="tag mono">{res}</span>
                {/each}
                {#each item.hdr_formats as hdr}
                  <span class="tag mono">{hdr}</span>
                {/each}
                {#each item.video_codecs as codec}
                  <span class="tag mono">{codec}</span>
                {/each}
              </div>
            </td>
            <td>
              <div class="cell-stack">
                <span class="mono">
                  {#if item.media_type === 'tv'}
                    {item.season_count} 季 · {item.episode_count} 集 · {item.library_file_count} 文件
                  {:else}
                    {item.library_file_count} 文件
                  {/if}
                </span>
                <span class="mono cell-sub">{formatSize(item.total_size)}</span>
              </div>
            </td>
            <td>
              {#if item.drives.length > 0}
                <div class="drive-badges">
                  {#each item.drives as badge (badge.drive_id)}
                    <span class="tag">{formatDriveBadge(badge)}</span>
                  {/each}
                </div>
              {:else}
                <span class="cell-sub">—</span>
              {/if}
            </td>
            <td>
              {#if item.shadowed_count > 0 || item.orphaned_count > 0}
                <div class="badge-group">
                  {#if item.shadowed_count > 0}
                    <span class="status status-partially_failed">
                      <span class="pulse-dot"></span>
                      重复 {item.shadowed_count}
                    </span>
                  {/if}
                  {#if item.orphaned_count > 0}
                    <span class="status status-failed">
                      <span class="pulse-dot"></span>
                      孤立 {item.orphaned_count}
                    </span>
                  {/if}
                </div>
              {:else}
                <span class="status status-succeeded">
                  <span class="pulse-dot"></span>
                  正常
                </span>
              {/if}
            </td>
            <td class="col-action">
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                onclick={() => onInspectItem(item.media_item_id)}
              >
                查看详情
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#if catalog && catalog.total_pages > 1}
    <div class="pager" aria-label="媒体库分页">
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={catalog.page <= 1}
        onclick={() => onQueryChange({ page: catalog.page - 1 })}
      >
        上一页
      </button>
      <span class="pager-meta mono">
        第 {catalog.page} / {catalog.total_pages} 页 · 共 {catalog.total} 部
      </span>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={catalog.page >= catalog.total_pages}
        onclick={() => onQueryChange({ page: catalog.page + 1 })}
      >
        下一页
      </button>
    </div>
  {/if}
{/if}

<style>
  .catalog-kpi-strip {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 10px;
    margin-bottom: 14px;
  }

  .kpi-pill {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px 10px;
    padding: 10px 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
    text-align: left;
    color: inherit;
  }

  .kpi-button {
    cursor: pointer;
    transition: border-color 0.16s ease, background 0.16s ease;
  }

  .kpi-button:hover {
    border-color: rgba(255, 255, 255, 0.18);
    background: var(--color-bb-panel);
  }

  .kpi-button.is-warn {
    border-color: rgba(245, 158, 11, 0.3);
  }

  .kpi-button.is-danger {
    border-color: rgba(244, 63, 94, 0.3);
  }

  .kpi-label {
    font-size: 11px;
    font-weight: 650;
    color: var(--color-bb-muted);
  }

  .kpi-val {
    font-size: 18px;
    font-weight: 750;
    color: #ffffff;
  }

  .kpi-sub {
    margin-left: auto;
    font-size: 11px;
    color: var(--color-bb-muted);
  }

  .catalog-sub-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 10px;
  }

  .badge-group,
  .drive-badges {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }

  .pager {
    align-items: center;
  }

  .pager-meta {
    font-size: 12px;
    color: var(--color-bb-muted);
    padding: 0 6px;
  }

  .delete-confirm-list {
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .delete-confirm-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 10px;
    border-radius: 6px;
    border: 1px solid rgba(244, 63, 94, 0.24);
    background: rgba(10, 14, 20, 0.55);
  }

  .delete-confirm-main {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .delete-confirm-main strong {
    font-size: 13px;
    color: #ffffff;
  }

  .confirm-copy {
    margin: 0;
    font-size: 13px;
    line-height: 1.55;
    color: var(--color-bb-muted);
  }

  .confirm-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
  }
</style>
