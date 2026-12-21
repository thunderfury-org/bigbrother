<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import CheckSquare from '@lucide/svelte/icons/check-square';
  import Square from '@lucide/svelte/icons/square';
  import Download from '@lucide/svelte/icons/download';
  import User from '@lucide/svelte/icons/user';
  import Clock from '@lucide/svelte/icons/clock';
  import MessageSquare from '@lucide/svelte/icons/message-square';
  import Copy from '@lucide/svelte/icons/copy';
  import Check from '@lucide/svelte/icons/check';
  import FileSearch from '@lucide/svelte/icons/file-search';
  import {
    ApiError,
    searchFiles,
    importFiles,
    searchCommunityThreads,
    importCommunityThreads,
    type FileSearchItem,
    type ImportFileResult,
    type CommunityThread,
    type CommunityImportResult,
  } from '../lib/api';
  import ImportSummaryItems from '../lib/ImportSummaryItems.svelte';
  import Skeleton from '../lib/Skeleton.svelte';
  import EmptyState from '../lib/ui/EmptyState.svelte';
  import ErrorState from '../lib/ui/ErrorState.svelte';
  import TextTooltip from '../lib/ui/TextTooltip.svelte';
  import { copyToClipboard } from '../lib/clipboard';
  import { toasts } from '../lib/toast.svelte';
  import { formatSize, statusLabel } from '../lib/importDisplay';

  let keyword = $state('');
  let limit = $state(50);
  let items: FileSearchItem[] = $state([]);
  let threads: CommunityThread[] = $state([]);
  let fileLoading = $state(false);
  let communityLoading = $state(false);
  let fileError = $state('');
  let communityError = $state('');
  let hasSearched = $state(false);
  let activeTab: 'files' | 'community' = $state('files');
  let searchSeq = 0;

  let copiedHashId = $state<number | null>(null);
  let selectedIds: Set<number> = $state(new Set());
  let importing = $state(false);
  let importOpen = $state(false);
  let importLabel = $state('');
  let importFileResults: ImportFileResult[] | null = $state(null);
  let importCommunityResults: CommunityImportResult[] | null = $state(null);

  function run() {
    const q = keyword.trim();
    if (!q) return;
    const seq = ++searchSeq;
    hasSearched = true;
    fileLoading = true;
    communityLoading = true;
    fileError = '';
    communityError = '';
    selectedIds = new Set();
    items = [];
    threads = [];

    void searchFiles(q, limit)
      .then((page) => {
        if (seq !== searchSeq) return;
        items = page.items;
      })
      .catch((err) => {
        if (seq !== searchSeq) return;
        items = [];
        const msg = err instanceof ApiError ? `文件搜索失败: ${err.body}` : String(err);
        fileError = msg;
        toasts.error(msg);
      })
      .finally(() => {
        if (seq !== searchSeq) return;
        fileLoading = false;
      });

    void searchCommunityThreads(q, limit)
      .then((page) => {
        if (seq !== searchSeq) return;
        threads = page.items;
      })
      .catch((err) => {
        if (seq !== searchSeq) return;
        threads = [];
        const msg = err instanceof ApiError ? `社区搜索失败: ${err.body}` : String(err);
        communityError = msg;
        toasts.error(msg);
      })
      .finally(() => {
        if (seq !== searchSeq) return;
        communityLoading = false;
      });
  }

  function reset() {
    keyword = '';
    limit = 50;
    items = [];
    threads = [];
    fileError = '';
    communityError = '';
    hasSearched = false;
    fileLoading = false;
    communityLoading = false;
    searchSeq += 1;
    selectedIds = new Set();
    activeTab = 'files';
    closeImport();
  }

  function toggleSelect(id: number) {
    if (selectedIds.has(id)) {
      selectedIds.delete(id);
    } else {
      selectedIds.add(id);
    }
    selectedIds = new Set(selectedIds);
  }

  function selectAll() {
    selectedIds = new Set(items.map((item) => item.id));
  }

  function deselectAll() {
    selectedIds = new Set();
  }

  async function copyHash(item: FileSearchItem) {
    try {
      await copyToClipboard(item.hash_value);
      copiedHashId = item.id;
      setTimeout(() => {
        if (copiedHashId === item.id) copiedHashId = null;
      }, 1800);
      toasts.success('已复制完整哈希值');
    } catch {
      toasts.error('复制失败，请手动复制哈希值');
    }
  }

  function fileLabel(item: FileSearchItem): string {
    return item.locations[0]?.file_name || `${item.hash_type}:${item.hash_value.slice(0, 8)}`;
  }

  function fileLabelById(id: number): string {
    const item = items.find((entry) => entry.id === id);
    return item ? fileLabel(item) : `文件 #${id}`;
  }

  function openImport(label: string) {
    importOpen = true;
    importing = true;
    importLabel = label;
    importFileResults = null;
    importCommunityResults = null;
  }

  function closeImport() {
    if (importing) return;
    importOpen = false;
    importLabel = '';
    importFileResults = null;
    importCommunityResults = null;
  }

  async function runFileImport(ids: number[], label: string) {
    if (ids.length === 0 || importing) return;
    openImport(label);
    try {
      const resp = await importFiles(ids);
      importFileResults = resp.results;
      selectedIds = new Set();
      toasts.success(`已完成 ${ids.length} 个文件的导入解析`);
    } catch (err) {
      const msg = err instanceof ApiError ? `导入失败: ${err.body}` : String(err);
      toasts.error(msg);
    } finally {
      importing = false;
    }
  }

  async function runCommunityImport(thread: CommunityThread) {
    if (importing) return;
    openImport(thread.title);
    try {
      const resp = await importCommunityThreads([thread.tid]);
      importCommunityResults = resp.results;
      toasts.success(`已完成帖子「${thread.title}」的导入`);
    } catch (err) {
      const msg = err instanceof ApiError ? `导入失败: ${err.body}` : String(err);
      toasts.error(msg);
    } finally {
      importing = false;
    }
  }

  function importSelectedFiles() {
    const ids = Array.from(selectedIds);
    const label = ids.length === 1 ? fileLabelById(ids[0]) : `${ids.length} 个文件`;
    return runFileImport(ids, label);
  }

  $effect(() => {
    if (!importOpen) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') closeImport();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  const currentCount = $derived(activeTab === 'files' ? items.length : threads.length);
  const currentLoading = $derived(activeTab === 'files' ? fileLoading : communityLoading);
  const currentError = $derived(activeTab === 'files' ? fileError : communityError);
</script>

<section>
  <header class="page-header">
    <h1 class="page-title">
      搜索中心
      {#if hasSearched && !currentLoading && !currentError}
        <span class="page-count">{currentCount} 条结果</span>
      {/if}
    </h1>
  </header>

  <form
    class="toolbar"
    onsubmit={(e) => {
      e.preventDefault();
      run();
    }}
  >
    <div class="search-wrap">
      <Search class="search-icon" size={16} />
      <input
        type="text"
        bind:value={keyword}
        placeholder="输入文件名、路径、描述或片名关键字…"
        class="input"
        disabled={importing}
      />
    </div>
    <label class="field">
      <span class="field-label">条数限制</span>
      <select bind:value={limit} class="select" disabled={importing}>
        <option value={20}>20 条</option>
        <option value={50}>50 条</option>
        <option value={100}>100 条</option>
        <option value={200}>200 条</option>
      </select>
    </label>
    <button type="submit" class="btn btn-primary" disabled={importing || !keyword.trim()}>
      <Search size={15} />
      <span>搜索</span>
    </button>
    <button type="button" onclick={reset} class="btn btn-ghost" disabled={importing}>
      重置
    </button>
  </form>

  {#if hasSearched}
    <div class="tabs" role="tablist" aria-label="搜索来源">
      <button
        type="button"
        role="tab"
        class="tab"
        class:is-active={activeTab === 'files'}
        aria-selected={activeTab === 'files'}
        onclick={() => {
          activeTab = 'files';
        }}
      >
        文件索引
        {#if hasSearched && !fileLoading && !fileError}
          <span class="tab-count">{items.length}</span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        class="tab"
        class:is-active={activeTab === 'community'}
        aria-selected={activeTab === 'community'}
        onclick={() => {
          activeTab = 'community';
        }}
      >
        123分享社区
        {#if hasSearched && !communityLoading && !communityError}
          <span class="tab-count">{threads.length}</span>
        {/if}
      </button>
    </div>
  {/if}

  {#if activeTab === 'files' && items.length > 0}
    <div class="work-band">
      <div class="work-band-left">
        <button type="button" onclick={selectAll} class="btn btn-ghost btn-sm" disabled={importing}>
          <CheckSquare size={13} />
          <span>全选</span>
        </button>
        <button
          type="button"
          onclick={deselectAll}
          class="btn btn-ghost btn-sm"
          disabled={importing}
        >
          <Square size={13} />
          <span>取消</span>
        </button>
        <span class="work-count">{selectedIds.size} 项已选择</span>
      </div>
      <button
        type="button"
        onclick={importSelectedFiles}
        disabled={selectedIds.size === 0 || importing}
        class="btn btn-primary btn-sm"
      >
        <Download size={13} />
        <span>导入选中 ({selectedIds.size})</span>
      </button>
    </div>
  {/if}

  {#if currentLoading}
    <div class="data-table-wrap" style="padding: 18px 20px;">
      {#each Array(5) as _, i (i)}
        <div style="display: flex; gap: 16px; padding: 12px 0; border-bottom: 1px solid var(--color-bb-line);">
          <Skeleton width="36px" height="20px" />
          <Skeleton width="160px" height="20px" />
          <Skeleton width="320px" height="20px" />
          <Skeleton width="76px" height="20px" />
        </div>
      {/each}
    </div>
  {:else if !hasSearched}
    <EmptyState
      icon={FileSearch}
      title="检索文件索引与分享社区"
      description="输入片名、文件名、路径或描述关键字，回车即可同时搜索本地文件索引和 123 分享社区。"
    />
  {:else if currentError}
    <ErrorState
      title={activeTab === 'files' ? '文件索引搜索失败' : '社区搜索失败'}
      message={currentError}
      retrying={currentLoading}
      onRetry={run}
    />
  {:else if activeTab === 'files' && items.length === 0}
    <EmptyState
      icon={Search}
      title={`文件索引中未找到「${keyword}」`}
      description="可以切换至「123分享社区」标签页，或缩短关键字重新搜索。"
      actionLabel="重置搜索"
      onAction={reset}
    />
  {:else if activeTab === 'community' && threads.length === 0}
    <EmptyState
      icon={Search}
      title={`123分享社区中未找到「${keyword}」`}
      description="尝试更换更短的片名或中文/英文别名重新检索。"
      actionLabel="重置搜索"
      onAction={reset}
    />
  {:else if activeTab === 'files'}
    <div class="data-table-wrap">
      <table class="data-table">
        <thead>
          <tr>
            <th class="col-check"></th>
            <th>哈希 / 标识</th>
            <th class="col-num">文件大小</th>
            <th>文件名与位置描述</th>
            <th class="col-action">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each items as item (item.id)}
            <tr class:is-selected={selectedIds.has(item.id)}>
              <td class="col-check">
                <input
                  type="checkbox"
                  checked={selectedIds.has(item.id)}
                  disabled={importing}
                  onchange={() => toggleSelect(item.id)}
                  aria-label="选择文件"
                />
              </td>
              <td>
                <div class="hash-cell">
                  <TextTooltip text={`${item.hash_type}:${item.hash_value}`}>
                    <span class="mono" style="white-space: nowrap;">
                      <span class="hash-type">{item.hash_type}</span>{item.hash_value.slice(0, 12)}…
                    </span>
                  </TextTooltip>
                  <button
                    type="button"
                    class="hash-copy-btn"
                    onclick={() => void copyHash(item)}
                    aria-label="复制完整哈希"
                    title="复制完整哈希"
                  >
                    {#if copiedHashId === item.id}
                      <Check size={12} />
                    {:else}
                      <Copy size={12} />
                    {/if}
                  </button>
                </div>
              </td>
              <td class="mono col-num">{formatSize(item.size)}</td>
              <td>
                <div class="location-list cell-limit-lg">
                  {#each item.locations as loc}
                    <div class="cell-stack">
                      <TextTooltip text={loc.file_name} class="cell-title">
                        <span class="truncate-1">{loc.file_name}</span>
                      </TextTooltip>
                      {#if loc.file_path}
                        <TextTooltip text={loc.file_path} class="mono cell-sub">
                          <span class="truncate-1">{loc.file_path}</span>
                        </TextTooltip>
                      {/if}
                      {#if loc.descriptions.length}
                        <div>
                          {#each loc.descriptions as desc}
                            <TextTooltip text={desc}>
                              <span class="tag">{desc}</span>
                            </TextTooltip>
                          {/each}
                        </div>
                      {/if}
                    </div>
                  {/each}
                </div>
              </td>
              <td class="col-action">
                <button
                  type="button"
                  class="btn btn-ghost btn-sm"
                  disabled={importing}
                  onclick={() => runFileImport([item.id], fileLabel(item))}
                >
                  <Download size={13} />
                  <span>导入</span>
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else}
    <div class="data-table-wrap">
      <table class="data-table">
        <thead>
          <tr>
            <th>帖子标题与标签</th>
            <th>发布者</th>
            <th>时间</th>
            <th class="col-num">评论</th>
            <th class="col-action">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each threads as thread (thread.tid)}
            <tr>
              <td>
                <div class="cell-stack cell-limit-lg">
                  <TextTooltip text={thread.title}>
                    <a
                      class="cell-title truncate-1"
                      href={thread.url}
                      target="_blank"
                      rel="noreferrer"
                    >
                      {thread.title} <ExternalLink size={12} class="inline" />
                    </a>
                  </TextTooltip>
                  {#if thread.tags.length}
                    <div>
                      {#each thread.tags as tag}
                        <span class="tag">{tag}</span>
                      {/each}
                    </div>
                  {/if}
                </div>
              </td>
              <td>
                <div class="meta-inline">
                  <User size={13} />
                  <span>{thread.author}</span>
                </div>
              </td>
              <td>
                <div class="meta-inline mono">
                  <Clock size={13} />
                  <span>{thread.posted_at}</span>
                </div>
              </td>
              <td class="col-num">
                <div class="meta-inline meta-inline-right mono">
                  <MessageSquare size={13} />
                  <span>{thread.comments}</span>
                </div>
              </td>
              <td class="col-action">
                <button
                  type="button"
                  class="btn btn-ghost btn-sm"
                  disabled={importing}
                  onclick={() => runCommunityImport(thread)}
                >
                  <Download size={13} />
                  <span>导入</span>
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  {#if importOpen}
    <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
    <div
      class="modal-backdrop"
      role="presentation"
      onclick={(event) => {
        if (event.target === event.currentTarget) closeImport();
      }}
    >
      <div
        class="modal"
        role="dialog"
        tabindex="-1"
        aria-modal="true"
        aria-labelledby="import-dialog-title"
      >
        <header class="modal-header">
          <h2 id="import-dialog-title" class="modal-title">
            {importing ? '正在导入中' : '导入结果'}
          </h2>
          <button
            type="button"
            class="drawer-close"
            aria-label="关闭"
            disabled={importing}
            onclick={closeImport}
          >
            <X size={16} />
          </button>
        </header>
        <div class="modal-body">
          {#if importing}
            <div class="detail-grid">
              <p class="confirm-copy" style="margin: 0;">正在导入 {importLabel}，请稍候…</p>
              <Skeleton width="45%" height="22px" />
              <Skeleton width="100%" height="56px" />
              <Skeleton width="85%" height="20px" />
            </div>
          {:else if importFileResults && importFileResults.length > 0}
            {#each importFileResults as result (result.id)}
              <div class="import-summary" data-status={result.status}>
                <div class="result-row">
                  <span class="status status-{result.status}">
                    <span class="pulse-dot"></span>
                    {statusLabel(result.status)}
                  </span>
                  {#if !result.summary}
                    <span class="cell-title">{fileLabelById(result.id)}</span>
                  {/if}
                </div>
                {#if result.summary}
                  <ImportSummaryItems summary={result.summary} />
                {/if}
                {#if result.summary}
                  <div class="mono cell-sub" style="margin-top: 6px;">{fileLabelById(result.id)}</div>
                {/if}
                {#if result.error}
                  <div class="banner banner-error" style="margin-top: 8px; margin-bottom: 0;">
                    {result.error}
                  </div>
                {/if}
              </div>
            {/each}
          {:else if importCommunityResults && importCommunityResults.length > 0}
            {#each importCommunityResults as result, index (`${result.tid}-${index}`)}
              <div class="import-summary" data-status={result.status}>
                <div class="result-row">
                  <span class="status status-{result.status}">
                    <span class="pulse-dot"></span>
                    {statusLabel(result.status)}
                  </span>
                  {#if !result.summary}
                    <span class="cell-title">{result.thread_title}</span>
                  {/if}
                </div>
                {#if result.summary}
                  <ImportSummaryItems summary={result.summary} />
                {/if}
                {#if result.share_url}
                  <div class="mono cell-sub" style="margin-top: 6px;">{result.share_url}</div>
                {/if}
                {#if result.error}
                  <div class="banner banner-error" style="margin-top: 8px; margin-bottom: 0;">
                    {result.error}
                  </div>
                {/if}
              </div>
            {/each}
          {:else}
            <EmptyState compact title="没有返回导入结果" />
          {/if}
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .hash-cell {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .hash-copy-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border-radius: 5px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
    color: var(--color-bb-muted);
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .hash-copy-btn:hover {
    color: var(--color-bb-ink-strong);
    border-color: var(--color-bb-line-strong);
    background: var(--color-bb-surface-subtle);
  }

  .location-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .meta-inline {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--color-bb-muted);
    font-size: 12px;
    white-space: nowrap;
  }

  .meta-inline-right {
    justify-content: flex-end;
    color: var(--color-bb-ink);
  }
</style>
