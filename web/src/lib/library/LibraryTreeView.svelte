<script lang="ts">
  import CheckSquare from '@lucide/svelte/icons/check-square';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import Clapperboard from '@lucide/svelte/icons/clapperboard';
  import Folder from '@lucide/svelte/icons/folder';
  import Search from '@lucide/svelte/icons/search';
  import Square from '@lucide/svelte/icons/square';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import {
    ApiError,
    deleteMediaDirs,
    listMediaDirs,
    searchMediaDirs,
    type MediaDirItem,
  } from '../api';
  import { buildMediaDeletePayloadItem, formatDriveBadge } from '../mediaDisplay';
  import Skeleton from '../Skeleton.svelte';
  import ConfirmDialog from '../ui/ConfirmDialog.svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import ErrorState from '../ui/ErrorState.svelte';
  import TextTooltip from '../ui/TextTooltip.svelte';
  import { toasts } from '../toast.svelte';

  interface Props {
    onInspectItem: (mediaItemId: number) => void;
    onDeleted: () => Promise<void> | void;
    onCountChange?: (count: number, loading: boolean) => void;
  }

  let { onInspectItem, onDeleted, onCountChange }: Props = $props();

  type Crumb = { dir_id: string | null; name: string };

  let keyword = $state('');
  let mode: 'browse' | 'search' = $state('browse');
  let crumbs: Crumb[] = $state([{ dir_id: null, name: '库根' }]);
  let items: MediaDirItem[] = $state([]);
  let loading = $state(false);
  let loadError = $state('');

  let selected = $state(new Map<string, MediaDirItem>());
  let confirming = $state(false);
  let deleting = $state(false);

  const currentParentId = $derived(crumbs[crumbs.length - 1]?.dir_id ?? null);
  const deletableItems = $derived(items.filter((item) => item.deletable));
  const selectedEntries = $derived(Array.from(selected.values()));

  function notifyCount(nextItems: MediaDirItem[], nextLoading: boolean) {
    onCountChange?.(nextItems.length, nextLoading);
  }

  function itemPath(item: MediaDirItem): string {
    if (item.relative_path) return item.relative_path;
    const parent = crumbs.slice(1).map((crumb) => crumb.name).join('/');
    return parent ? `${parent}/${item.display_name}` : item.display_name;
  }

  function clearSelection() {
    selected = new Map();
    confirming = false;
  }

  async function loadBrowse(parentId: string | null) {
    loading = true;
    loadError = '';
    notifyCount(items, true);
    try {
      const page = await listMediaDirs(parentId);
      items = page.items;
    } catch (err) {
      const msg = err instanceof ApiError ? `加载目录失败: ${err.body}` : String(err);
      loadError = msg;
      toasts.error(msg);
      items = [];
    } finally {
      loading = false;
      notifyCount(items, false);
    }
  }

  async function loadSearch(query: string) {
    loading = true;
    loadError = '';
    notifyCount(items, true);
    try {
      const page = await searchMediaDirs(query);
      items = page.items;
    } catch (err) {
      const msg = err instanceof ApiError ? `搜索媒体目录失败: ${err.body}` : String(err);
      loadError = msg;
      toasts.error(msg);
      items = [];
    } finally {
      loading = false;
      notifyCount(items, false);
    }
  }

  export async function refresh() {
    if (mode === 'search') {
      await loadSearch(keyword.trim());
    } else {
      await loadBrowse(currentParentId);
    }
  }

  function search() {
    const query = keyword.trim();
    if (!query) return;
    mode = 'search';
    clearSelection();
    void loadSearch(query);
  }

  function reset() {
    keyword = '';
    mode = 'browse';
    crumbs = [{ dir_id: null, name: '库根' }];
    clearSelection();
    void loadBrowse(null);
  }

  function openFolder(item: MediaDirItem) {
    if (item.deletable) return;
    crumbs = [...crumbs, { dir_id: item.dir_id, name: item.display_name }];
    clearSelection();
    void loadBrowse(item.dir_id);
  }

  function jumpTo(index: number) {
    if (index >= crumbs.length - 1) return;
    crumbs = crumbs.slice(0, index + 1);
    mode = 'browse';
    clearSelection();
    void loadBrowse(crumbs[index].dir_id);
  }

  function toggleSelect(item: MediaDirItem) {
    if (!item.deletable) return;
    const next = new Map(selected);
    if (next.has(item.dir_id)) {
      next.delete(item.dir_id);
    } else {
      next.set(item.dir_id, item);
    }
    selected = next;
    confirming = false;
  }

  function selectAll() {
    selected = new Map(deletableItems.map((item) => [item.dir_id, item]));
    confirming = false;
  }

  async function confirmDelete() {
    if (selectedEntries.length === 0) return;
    deleting = true;
    const payload = selectedEntries.map((item) => buildMediaDeletePayloadItem(item, itemPath(item)));
    try {
      await deleteMediaDirs(payload);
      const count = payload.length;
      clearSelection();
      toasts.success(`已成功删除 ${count} 个媒体条目及其关联文件`);
      await Promise.all([refresh(), Promise.resolve(onDeleted())]);
    } catch (err) {
      const msg = err instanceof ApiError ? `删除失败: ${err.body}` : String(err);
      toasts.error(msg);
    } finally {
      deleting = false;
    }
  }

  function onFolderKey(event: KeyboardEvent, item: MediaDirItem) {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      openFolder(item);
    }
  }

  void loadBrowse(null);
</script>

<form
  class="toolbar"
  onsubmit={(e) => {
    e.preventDefault();
    search();
  }}
>
  <div class="search-wrap">
    <Search class="search-icon" size={16} />
    <input
      type="text"
      bind:value={keyword}
      placeholder="输入媒体目录名称搜索…"
      class="input"
    />
  </div>
  <button type="submit" class="btn btn-primary" disabled={!keyword.trim()}>
    <Search size={15} />
    <span>搜索</span>
  </button>
  <button type="button" onclick={reset} class="btn btn-ghost">重置</button>
</form>

{#if mode === 'browse'}
  <nav class="crumbs" aria-label="目录路径">
    {#each crumbs as crumb, index}
      {#if index > 0}
        <span class="crumb-sep">
          <ChevronRight size={14} />
        </span>
      {/if}
      {#if index < crumbs.length - 1}
        <button type="button" class="crumb-link" onclick={() => jumpTo(index)}>
          {crumb.name}
        </button>
      {:else}
        <span class="crumb-current">{crumb.name}</span>
      {/if}
    {/each}
  </nav>
{/if}

{#if deletableItems.length > 0}
  <div class="work-band">
    <div class="work-band-left">
      <button type="button" onclick={selectAll} class="btn btn-ghost btn-sm">
        <CheckSquare size={13} />
        <span>全选</span>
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

<ConfirmDialog
  open={confirming && selectedEntries.length > 0}
  title="确认批量删除媒体条目"
  description="将从所列关联网盘中删除对应远程媒体目录或文件，并同步清理本地媒体数据库与 STRM/字幕文件："
  confirmLabel={deleting ? '正在删除中…' : '确认删除'}
  loading={deleting}
  onConfirm={confirmDelete}
  onCancel={() => {
    confirming = false;
  }}
>
  <ul class="delete-confirm-list">
    {#each selectedEntries as entry (entry.dir_id)}
      <li class="delete-confirm-item">
        <div class="delete-confirm-main">
          <strong>{entry.display_name}</strong>
          <span class="mono cell-sub">{itemPath(entry)}</span>
        </div>
        {#if entry.drives && entry.drives.length > 0}
          <div class="drive-badges">
            {#each entry.drives as badge (badge.drive_id)}
              <span class="tag">{formatDriveBadge(badge)}</span>
            {/each}
          </div>
        {/if}
      </li>
    {/each}
  </ul>
</ConfirmDialog>

{#if loading}
  <div class="data-table-wrap" style="padding: 18px 20px;">
    {#each Array(5) as _, i (i)}
      <div
        style="display: flex; gap: 16px; padding: 12px 0; border-bottom: 1px solid var(--color-bb-line);"
      >
        <Skeleton width="30px" height="20px" />
        <Skeleton width="220px" height="20px" />
        <Skeleton width="320px" height="20px" />
      </div>
    {/each}
  </div>
{:else if loadError}
  <ErrorState title="目录加载失败" message={loadError} retrying={loading} onRetry={refresh} />
{:else if items.length === 0}
  <EmptyState
    icon={Folder}
    title={mode === 'search' ? '没有匹配的媒体目录' : '这个目录目前为空'}
    description={mode === 'search'
      ? '尝试更换更短的目录关键字或返回库根浏览。'
      : '当前路径下暂无子目录或媒体条目。'}
    actionLabel={mode === 'search' || crumbs.length > 1 ? '返回库根' : ''}
    onAction={mode === 'search' || crumbs.length > 1 ? reset : undefined}
  />
{:else}
  <div class="data-table-wrap">
    <table class="data-table">
      <thead>
        <tr>
          <th class="col-check"></th>
          <th>目录 / 媒体名称</th>
          <th>所属网盘</th>
          <th>完整相对路径</th>
          <th class="col-action">操作</th>
        </tr>
      </thead>
      <tbody>
        {#each items as item (item.dir_id)}
          {const relPath = $derived(itemPath(item))}
          {#if item.deletable}
            <tr class={{ "is-selected": selected.has(item.dir_id) }}>
              <td class="col-check">
                <input
                  type="checkbox"
                  checked={selected.has(item.dir_id)}
                  onchange={() => toggleSelect(item)}
                  aria-label="选择媒体目录"
                />
              </td>
              <td>
                <div class="cell-stack cell-limit">
                  <button
                    type="button"
                    class="name-button"
                    onclick={() =>
                      item.media_item_id != null
                        ? onInspectItem(item.media_item_id)
                        : toggleSelect(item)}
                  >
                    <Clapperboard size={15} class="tree-media-icon shrink-0" />
                    <TextTooltip text={item.display_name} class="cell-title">
                      <span class="truncate-1">{item.display_name}</span>
                    </TextTooltip>
                  </button>
                  {#if item.library_file_count !== undefined}
                    <span class="cell-sub mono">{item.library_file_count} 个本地文件</span>
                  {/if}
                </div>
              </td>
              <td>
                {#if item.drives && item.drives.length > 0}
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
                <div class="cell-limit">
                  <TextTooltip text={relPath} class="mono cell-sub">
                    <span class="truncate-1">{relPath}</span>
                  </TextTooltip>
                </div>
              </td>
              <td class="col-action">
                {#if item.media_item_id != null}
                  <button
                    type="button"
                    class="btn btn-ghost btn-sm"
                    onclick={() => onInspectItem(item.media_item_id!)}
                  >
                    查看详情
                  </button>
                {:else}
                  <span class="cell-sub">—</span>
                {/if}
              </td>
            </tr>
          {:else}
            <tr
              class="is-clickable"
              tabindex="0"
              onclick={() => openFolder(item)}
              onkeydown={(event) => onFolderKey(event, item)}
            >
              <td class="col-check"></td>
              <td>
                <div class="name-cell">
                  <Folder size={15} class="tree-folder-icon" />
                  <span class="cell-title">{item.display_name}</span>
                  <ChevronRight size={14} class="tree-chevron-icon" />
                </div>
              </td>
              <td>
                {#if item.drives && item.drives.length > 0}
                  <div class="drive-badges">
                    {#each item.drives as badge (badge.drive_id)}
                      <span class="tag">{formatDriveBadge(badge)}</span>
                    {/each}
                  </div>
                {:else}
                  <span class="cell-sub">—</span>
                {/if}
              </td>
              <td class="mono cell-sub">—</td>
              <td class="col-action"><span class="cell-sub">—</span></td>
            </tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .drive-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  :global(.tree-media-icon) {
    color: var(--color-bb-run);
  }

  :global(.tree-folder-icon) {
    color: var(--color-bb-info);
  }

  :global(.tree-chevron-icon) {
    color: var(--color-bb-subtle);
  }

  .delete-confirm-list {
    margin: 0;
    padding: 0 4px 0 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 240px;
    overflow-y: auto;
  }

  .delete-confirm-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 10px 12px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-danger-border);
    background: var(--color-bb-danger-soft);
  }

  .delete-confirm-main {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .delete-confirm-main strong {
    font-size: 13px;
    color: var(--color-bb-ink-strong);
  }
</style>
