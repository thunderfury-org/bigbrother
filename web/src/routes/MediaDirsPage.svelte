<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import {
    ApiError,
    getLibrarySync,
    listDrives,
    listLibraryItems,
    startLibrarySync,
    type CatalogPage,
    type CatalogQueryParams,
    type DriveConfigView,
    type LibrarySyncStatus,
  } from '../lib/api';
  import LibrarySyncPanel from '../lib/LibrarySyncPanel.svelte';
  import LibraryAnomaliesModal from '../lib/library/LibraryAnomaliesModal.svelte';
  import LibraryCatalogView from '../lib/library/LibraryCatalogView.svelte';
  import LibraryTreeView from '../lib/library/LibraryTreeView.svelte';
  import MediaItemInspectorDrawer from '../lib/library/MediaItemInspectorDrawer.svelte';
  import { toasts } from '../lib/toast.svelte';

  type ViewMode = 'catalog' | 'tree';

  let viewMode = $state<ViewMode>('catalog');

  let configuredDrives = $state<DriveConfigView[]>([]);
  let syncStatus = $state<LibrarySyncStatus | null>(null);
  let confirmingSync = $state(false);
  let selectedSyncDriveId = $state('');
  let startingSync = $state(false);
  let seenRunning = $state(false);

  let catalogQuery = $state<CatalogQueryParams>({
    q: '',
    media_type: '',
    category: '',
    drive_id: '',
    anomaly: 'all',
    sort: 'updated_desc',
    page: 1,
    page_size: 24,
  });
  let catalog = $state<CatalogPage | null>(null);
  let catalogLoading = $state(false);
  let catalogError = $state('');
  let catalogFetchSeq = 0;

  let treeCount = $state(0);
  let treeLoading = $state(false);
  let treeViewRef = $state<{ refresh: () => Promise<void> } | null>(null);

  let inspectorItemId = $state<number | null>(null);
  let inspectorOpen = $state(false);

  let anomaliesOpen = $state(false);
  let anomaliesTab = $state<'shadowed' | 'orphans'>('shadowed');

  const syncing = $derived(syncStatus?.status === 'running' || startingSync);

  const anomalyBadgeCount = $derived.by(() => {
    if (catalog?.summary) {
      return catalog.summary.shadowed_file_count + catalog.summary.orphaned_file_count;
    }
    const shadowed = syncStatus?.shadowed_count ?? syncStatus?.conflict_count ?? 0;
    const orphan = syncStatus?.orphan_count ?? 0;
    return shadowed + orphan;
  });

  async function loadConfiguredDrives() {
    try {
      const resp = await listDrives();
      configuredDrives = resp.drives;
    } catch {
      // Non-fatal fallback: sync outcomes still provide per-drive actions.
    }
  }

  async function loadCatalog(query: CatalogQueryParams = catalogQuery) {
    const seq = ++catalogFetchSeq;
    catalogLoading = true;
    catalogError = '';
    try {
      const page = await listLibraryItems(query);
      if (seq !== catalogFetchSeq) return;
      catalog = page;
    } catch (err) {
      if (seq !== catalogFetchSeq) return;
      const msg = err instanceof ApiError ? `加载媒体库失败: ${err.body}` : String(err);
      catalogError = msg;
      toasts.error(msg);
      catalog = null;
    } finally {
      if (seq === catalogFetchSeq) {
        catalogLoading = false;
      }
    }
  }

  function handleQueryChange(patch: Partial<CatalogQueryParams>) {
    catalogQuery = { ...catalogQuery, ...patch };
    void loadCatalog(catalogQuery);
  }

  function handleResetQuery() {
    catalogQuery = {
      q: '',
      media_type: '',
      category: '',
      drive_id: '',
      anomaly: 'all',
      sort: 'updated_desc',
      page: 1,
      page_size: 24,
    };
    void loadCatalog(catalogQuery);
  }

  async function refreshActiveData() {
    await Promise.all([
      refreshSync(),
      loadCatalog(catalogQuery),
      viewMode === 'tree' && treeViewRef ? treeViewRef.refresh() : Promise.resolve(),
    ]);
  }

  function openInspector(mediaItemId: number) {
    inspectorItemId = mediaItemId;
    inspectorOpen = true;
  }

  function openAnomaliesModal(tab: 'shadowed' | 'orphans' = 'shadowed') {
    anomaliesTab = tab;
    anomaliesOpen = true;
  }

  function syncSummary(status: LibrarySyncStatus): string {
    return `新建 ${status.created} · 更新 ${status.modified} · 删除 ${status.deleted} · 未变化 ${status.unchanged}`;
  }

  function applySyncStatus(next: LibrarySyncStatus) {
    if (next.status === 'running') seenRunning = true;
    const finished = seenRunning && (next.status === 'succeeded' || next.status === 'failed');
    if (finished && next.status === 'succeeded') {
      toasts.success(`本地库同步完成：${syncSummary(next)}`);
      seenRunning = false;
      void loadCatalog(catalogQuery);
      if (viewMode === 'tree' && treeViewRef) {
        void treeViewRef.refresh();
      }
    }
    if (finished && next.status === 'failed') {
      toasts.error(`本地库同步失败: ${next.error || '未知错误'}`);
      seenRunning = false;
    }
    syncStatus = next;
  }

  async function refreshSync() {
    try {
      applySyncStatus(await getLibrarySync());
    } catch (err) {
      const msg = err instanceof ApiError ? `读取同步状态失败: ${err.body}` : String(err);
      toasts.error(msg);
    }
  }

  async function triggerSync(driveId?: string) {
    if (syncing) return;
    confirmingSync = false;
    startingSync = true;
    seenRunning = true;
    try {
      const target = driveId && driveId.trim().length > 0 ? driveId.trim() : undefined;
      applySyncStatus(await startLibrarySync(target));
    } catch (err) {
      seenRunning = syncStatus?.status === 'running';
      const msg = err instanceof ApiError ? `启动同步失败: ${err.body}` : String(err);
      toasts.error(msg);
    } finally {
      startingSync = false;
    }
  }

  $effect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && confirmingSync) confirmingSync = false;
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  $effect(() => {
    if (syncStatus?.status !== 'running') return;
    const id = setInterval(() => {
      void refreshSync();
    }, 1000);
    return () => clearInterval(id);
  });

  void refreshSync();
  void loadConfiguredDrives();
  void loadCatalog();
</script>

<section>
  <header class="page-header library-header">
    <h1 class="page-title">
      媒体库
      {#if viewMode === 'catalog' && !catalogLoading && catalog}
        <span class="page-count">{catalog.total} 部</span>
      {:else if viewMode === 'tree' && !treeLoading}
        <span class="page-count">{treeCount} 项</span>
      {/if}
    </h1>

    <div class="page-actions library-header-actions">
      <div class="seg seg-inline" role="group" aria-label="视图切换">
        <button
          type="button"
          class="seg-btn"
          class:is-active={viewMode === 'catalog'}
          aria-pressed={viewMode === 'catalog'}
          onclick={() => {
            viewMode = 'catalog';
          }}
        >
          编目视图
        </button>
        <button
          type="button"
          class="seg-btn"
          class:is-active={viewMode === 'tree'}
          aria-pressed={viewMode === 'tree'}
          onclick={() => {
            viewMode = 'tree';
          }}
        >
          目录树
        </button>
      </div>

      <button type="button" class="btn btn-ghost" onclick={() => openAnomaliesModal('shadowed')}>
        <AlertTriangle size={15} class={anomalyBadgeCount > 0 ? 'anomaly-icon' : ''} />
        <span>异常治理</span>
        {#if anomalyBadgeCount > 0}
          <span class="anomaly-pill mono">{anomalyBadgeCount}</span>
        {/if}
      </button>

      <button
        type="button"
        class="btn btn-primary"
        disabled={syncing}
        onclick={() => {
          selectedSyncDriveId = '';
          confirmingSync = true;
        }}
      >
        <RefreshCw size={15} class={syncing ? 'animate-spin' : ''} />
        <span>{syncing ? '同步中…' : '同步本地库'}</span>
      </button>
    </div>
  </header>

  <LibrarySyncPanel
    {syncStatus}
    {configuredDrives}
    {syncing}
    {startingSync}
    {confirmingSync}
    selectedDriveId={selectedSyncDriveId}
    onSelectDriveId={(id) => (selectedSyncDriveId = id)}
    onCancelConfirm={() => {
      confirmingSync = false;
    }}
    onConfirmSync={() => void triggerSync(selectedSyncDriveId || undefined)}
    onSyncSingleDrive={(driveId) => void triggerSync(driveId)}
    onOpenAnomalies={openAnomaliesModal}
  />

  {#if viewMode === 'catalog'}
    <LibraryCatalogView
      {catalog}
      loading={catalogLoading}
      error={catalogError}
      {configuredDrives}
      query={catalogQuery}
      onQueryChange={handleQueryChange}
      onResetQuery={handleResetQuery}
      onRetry={() => void loadCatalog(catalogQuery)}
      onInspectItem={openInspector}
      onOpenAnomalies={openAnomaliesModal}
      onDeleted={refreshActiveData}
    />
  {:else}
    <LibraryTreeView
      bind:this={treeViewRef}
      onInspectItem={openInspector}
      onDeleted={refreshActiveData}
      onCountChange={(count, nextLoading) => {
        treeCount = count;
        treeLoading = nextLoading;
      }}
    />
  {/if}
</section>

<MediaItemInspectorDrawer
  open={inspectorOpen}
  itemId={inspectorItemId}
  onClose={() => {
    inspectorOpen = false;
  }}
  onChanged={refreshActiveData}
/>

<LibraryAnomaliesModal
  open={anomaliesOpen}
  initialTab={anomaliesTab}
  onClose={() => {
    anomaliesOpen = false;
  }}
  onInspectMedia={openInspector}
  onChanged={refreshActiveData}
/>

<style>
  .library-header {
    flex-wrap: wrap;
  }

  .library-header-actions {
    flex-wrap: wrap;
  }

  .seg-inline {
    margin-bottom: 0;
  }

  :global(.anomaly-icon) {
    color: var(--color-bb-run);
  }

  .anomaly-pill {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 18px;
    padding: 0 5px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 700;
    background: var(--color-bb-run-soft);
    border: 1px solid var(--color-bb-run-border);
    color: var(--color-bb-run-text);
  }
</style>
