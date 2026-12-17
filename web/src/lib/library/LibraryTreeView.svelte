<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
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
    notifyCount(items, true);
    try {
      const page = await listMediaDirs(parentId);
      items = page.items;
    } catch (err) {
      const msg = err instanceof ApiError ? `加载目录失败: ${err.body}` : String(err);
      toasts.error(msg);
      items = [];
    } finally {
      loading = false;
      notifyCount(items, false);
    }
  }

  async function loadSearch(query: string) {
    loading = true;
    notifyCount(items, true);
    try {
      const page = await searchMediaDirs(query);
      items = page.items;
    } catch (err) {
      const msg = err instanceof ApiError ? `搜索媒体目录失败: ${err.body}` : String(err);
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

  $effect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && confirming) confirming = false;
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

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

{#if confirming && selectedEntries.length > 0}
  <div
    class="panel"
    role="region"
    aria-label="确认删除媒体"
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
    <div class="confirm-actions">
      <button type="button" class="btn btn-danger btn-sm" onclick={confirmDelete} disabled={deleting}>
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
{:else if items.length === 0}
  <div class="empty">{mode === 'search' ? '没有匹配的媒体目录' : '这个目录目前为空'}</div>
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
          {#if item.deletable}
            <tr class:is-selected={selected.has(item.dir_id)}>
              <td class="col-check">
                <input
                  type="checkbox"
                  checked={selected.has(item.dir_id)}
                  onchange={() => toggleSelect(item)}
                  aria-label="选择媒体目录"
                />
              </td>
              <td>
                <div class="cell-stack">
                  <button
                    type="button"
                    class="name-button"
                    onclick={() =>
                      item.media_item_id != null
                        ? onInspectItem(item.media_item_id)
                        : toggleSelect(item)}
                  >
                    <Clapperboard size={15} class="text-amber-400" />
                    <span class="cell-title">{item.display_name}</span>
                  </button>
                  {#if item.library_file_count !== undefined}
                    <span class="cell-sub">{item.library_file_count} 个本地文件</span>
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
              <td class="mono cell-sub text-slate-400">{itemPath(item)}</td>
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
                  <Folder size={15} class="text-sky-400" />
                  <span class="cell-title">{item.display_name}</span>
                  <ChevronRight size={14} class="text-slate-500" />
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
              <td class="mono cell-sub text-slate-500">—</td>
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

  .name-button {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    cursor: pointer;
    text-align: left;
  }

  .name-cell {
    display: inline-flex;
    align-items: center;
    gap: 7px;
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
