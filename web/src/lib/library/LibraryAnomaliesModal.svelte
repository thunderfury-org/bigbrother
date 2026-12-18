<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import {
    ApiError,
    cleanupOrphanDriveFile,
    deleteShadowedDriveFile,
    getLibraryAnomalies,
    type LibraryAnomaliesView,
  } from '../api';
  import { formatSize } from '../importDisplay';
  import { formatEpisodeCode, formatShadowedLocation } from '../mediaDisplay';
  import Skeleton from '../Skeleton.svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import ErrorState from '../ui/ErrorState.svelte';
  import { toasts } from '../toast.svelte';

  interface Props {
    open: boolean;
    initialTab?: 'shadowed' | 'orphans';
    onClose: () => void;
    onInspectMedia: (mediaItemId: number) => void;
    onChanged: () => Promise<void> | void;
  }

  let {
    open,
    initialTab = 'shadowed',
    onClose,
    onInspectMedia,
    onChanged,
  }: Props = $props();

  let activeTab = $state<'shadowed' | 'orphans'>('shadowed');
  let loading = $state(false);
  let loadError = $state('');
  let anomalies = $state<LibraryAnomaliesView>({
    shadowed_files: [],
    orphaned_files: [],
  });

  let confirmShadowedId = $state<number | null>(null);
  let deletingShadowedId = $state<number | null>(null);
  let confirmOrphanAction = $state<{ id: number; dbOnly: boolean } | null>(null);
  let cleaningOrphanId = $state<number | null>(null);

  let fetchSeq = 0;

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return {
      destroy() {
        node.remove();
      },
    };
  }

  async function loadAnomalies(showSkeleton = true) {
    const seq = ++fetchSeq;
    if (showSkeleton) loading = true;
    loadError = '';
    try {
      const next = await getLibraryAnomalies();
      if (seq !== fetchSeq) return;
      anomalies = next;
    } catch (err) {
      if (seq !== fetchSeq) return;
      loadError = err instanceof ApiError ? `读取异常列表失败: ${err.body}` : String(err);
    } finally {
      if (seq === fetchSeq && showSkeleton) {
        loading = false;
      }
    }
  }

  $effect(() => {
    if (open) {
      activeTab = initialTab;
      confirmShadowedId = null;
      confirmOrphanAction = null;
      void loadAnomalies(true);
    }
  });

  $effect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && open) {
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  async function handleDeleteShadowed(driveFileId: number) {
    if (deletingShadowedId != null) return;
    deletingShadowedId = driveFileId;
    try {
      await deleteShadowedDriveFile(driveFileId);
      toasts.success('已清理重复源文件');
      confirmShadowedId = null;
      await Promise.all([loadAnomalies(false), Promise.resolve(onChanged())]);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `清理失败: ${err.body}` : String(err));
    } finally {
      deletingShadowedId = null;
    }
  }

  async function handleCleanupOrphan(driveFileId: number, dbOnly: boolean) {
    if (cleaningOrphanId != null) return;
    cleaningOrphanId = driveFileId;
    try {
      await cleanupOrphanDriveFile(driveFileId, dbOnly);
      toasts.success(dbOnly ? '已移除孤立记录' : '已移入回收站并清理记录');
      confirmOrphanAction = null;
      await Promise.all([loadAnomalies(false), Promise.resolve(onChanged())]);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `清理失败: ${err.body}` : String(err));
    } finally {
      cleaningOrphanId = null;
    }
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
  <div
    class="modal-backdrop"
    role="presentation"
    use:portal
    onclick={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}
  >
    <div
      class="modal anomalies-modal"
      role="dialog"
      aria-modal="true"
      aria-label="媒体库异常治理"
      tabindex="-1"
    >
      <header class="modal-header">
        <h2 class="modal-title anomaly-modal-title">
          <AlertTriangle size={18} class="anomaly-warn-icon" />
          <span>异常治理中心</span>
        </h2>
        <button type="button" class="drawer-close" aria-label="关闭" onclick={onClose}>
          <X size={16} />
        </button>
      </header>

      <div class="modal-body">
        <div class="tabs" role="tablist" aria-label="异常类型">
          <button
            type="button"
            role="tab"
            class="tab"
            class:is-active={activeTab === 'shadowed'}
            aria-selected={activeTab === 'shadowed'}
            onclick={() => {
              activeTab = 'shadowed';
            }}
          >
            <span>跨网盘重复文件</span>
            <span class="tab-count">{anomalies.shadowed_files.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            class="tab"
            class:is-active={activeTab === 'orphans'}
            aria-selected={activeTab === 'orphans'}
            onclick={() => {
              activeTab = 'orphans';
            }}
          >
            <span>孤立异常文件</span>
            <span class="tab-count">{anomalies.orphaned_files.length}</span>
          </button>
        </div>

        {#if loading}
          <div class="detail-grid">
            <Skeleton width="100%" height="72px" />
            <Skeleton width="100%" height="72px" />
          </div>
        {:else if loadError}
          <ErrorState
            compact
            title="读取异常列表失败"
            message={loadError}
            retrying={loading}
            onRetry={() => loadAnomalies(true)}
          />
        {:else if activeTab === 'shadowed'}
          {#if anomalies.shadowed_files.length === 0}
            <EmptyState
              compact
              icon={CheckCircle2}
              title="没有跨网盘重复文件"
              description="当前所有媒体条目均保持 1:1 唯一主源映射。"
            />
          {:else}
            <p class="confirm-copy">
              系统已按网盘优先级和媒体规格自动保留最优源文件用于本地 1:1 映射。若需节省网盘空间，可手动确认后清理下方多余副本。
            </p>
            <div class="anomaly-list">
              {#each anomalies.shadowed_files as shadow (shadow.drive_file_id)}
                <article
                  class="anomaly-card"
                  data-testid={`anomaly-shadow-${shadow.drive_file_id}`}
                >
                  <div class="anomaly-head">
                    <strong>{formatShadowedLocation(shadow)}</strong>
                    <button
                      type="button"
                      class="btn btn-ghost btn-sm"
                      onclick={() => {
                        onClose();
                        onInspectMedia(shadow.media_item_id);
                      }}
                    >
                      <span>查看详情</span>
                      <ExternalLink size={12} />
                    </button>
                  </div>

                  <div class="anomaly-compare">
                    <div class="compare-line is-winner">
                      <span class="tag">生效主源</span>
                      <span>{shadow.winner_drive_name}</span>
                      <span class="mono">{formatSize(shadow.winner_size)}</span>
                      <span class="mono path-copy">{shadow.winner_remote_path}</span>
                    </div>
                    <div class="compare-line is-shadowed">
                      <span class="tag">多余副本</span>
                      <span>{shadow.drive_name}</span>
                      <span class="mono">{formatSize(shadow.size)}</span>
                      <span class="mono path-copy">{shadow.remote_path}</span>
                    </div>
                  </div>

                  <div class="anomaly-actions">
                    {#if confirmShadowedId === shadow.drive_file_id}
                      <button
                        type="button"
                        class="btn btn-danger btn-sm"
                        disabled={deletingShadowedId === shadow.drive_file_id}
                        onclick={() => void handleDeleteShadowed(shadow.drive_file_id)}
                      >
                        <Trash2 size={12} />
                        <span>确认移入回收站并清理</span>
                      </button>
                      <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        disabled={deletingShadowedId === shadow.drive_file_id}
                        onclick={() => {
                          confirmShadowedId = null;
                        }}
                      >
                        取消
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="btn btn-danger-ghost btn-sm"
                        onclick={() => {
                          confirmShadowedId = shadow.drive_file_id;
                        }}
                      >
                        <Trash2 size={12} />
                        <span>清理重复文件</span>
                      </button>
                    {/if}
                  </div>
                </article>
              {/each}
            </div>
          {/if}
        {:else if anomalies.orphaned_files.length === 0}
          <EmptyState
            compact
            icon={CheckCircle2}
            title="没有孤立异常文件"
            description="所有扫描到的网盘文件均已正确绑定到本地媒体库。"
          />
        {:else}
          <p class="confirm-copy">
            以下网盘文件未能绑定到本地 STRM（例如命名异常、特典花絮或清理残留）。可移入网盘回收站并清理记录，或仅移除本地记录。
          </p>
          <div class="anomaly-list">
            {#each anomalies.orphaned_files as orphan (orphan.drive_file_id)}
              <article class="anomaly-card" data-testid={`anomaly-orphan-${orphan.drive_file_id}`}>
                <div class="anomaly-head">
                  <div class="orphan-headline">
                    <strong>{orphan.drive_name}</strong>
                    {#if orphan.media_title}
                      <span class="tag">
                        {orphan.media_title}
                        {#if orphan.season_number != null && orphan.episode_number != null}
                          · {formatEpisodeCode(orphan.season_number, orphan.episode_number)}
                        {/if}
                      </span>
                    {/if}
                    <span class="mono cell-sub">{formatSize(orphan.size)}</span>
                  </div>
                  {#if orphan.media_item_id != null}
                    <button
                      type="button"
                      class="btn btn-ghost btn-sm"
                      onclick={() => {
                        onClose();
                        onInspectMedia(orphan.media_item_id!);
                      }}
                    >
                      <span>查看详情</span>
                      <ExternalLink size={12} />
                    </button>
                  {/if}
                </div>

                <div class="mono path-copy">{orphan.remote_path}</div>
                {#if orphan.orphaned_reason}
                  <div class="orphan-reason">异常原因：{orphan.orphaned_reason}</div>
                {/if}

                <div class="anomaly-actions">
                  {#if confirmOrphanAction?.id === orphan.drive_file_id}
                    <button
                      type="button"
                      class="btn btn-danger btn-sm"
                      disabled={cleaningOrphanId === orphan.drive_file_id}
                      onclick={() =>
                        void handleCleanupOrphan(
                          orphan.drive_file_id,
                          confirmOrphanAction?.dbOnly ?? false,
                        )}
                    >
                      <Trash2 size={12} />
                      <span>
                        {confirmOrphanAction.dbOnly ? '确认仅清理记录' : '确认删网盘并清理'}
                      </span>
                    </button>
                    <button
                      type="button"
                      class="btn btn-ghost btn-sm"
                      disabled={cleaningOrphanId === orphan.drive_file_id}
                      onclick={() => {
                        confirmOrphanAction = null;
                      }}
                    >
                      取消
                    </button>
                  {:else}
                    <button
                      type="button"
                      class="btn btn-danger-ghost btn-sm"
                      onclick={() => {
                        confirmOrphanAction = { id: orphan.drive_file_id, dbOnly: false };
                      }}
                    >
                      <Trash2 size={12} />
                      <span>移入回收站并清理</span>
                    </button>
                    <button
                      type="button"
                      class="btn btn-ghost btn-sm"
                      onclick={() => {
                        confirmOrphanAction = { id: orphan.drive_file_id, dbOnly: true };
                      }}
                    >
                      仅清理记录
                    </button>
                  {/if}
                </div>
              </article>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .anomalies-modal {
    width: 720px;
  }

  .anomaly-modal-title {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  :global(.anomaly-warn-icon) {
    color: var(--color-bb-run);
  }

  .anomaly-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .anomaly-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 16px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .anomaly-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    color: var(--color-bb-ink-strong);
    font-size: 13px;
  }

  .orphan-headline {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .anomaly-compare {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .compare-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    padding: 6px 10px;
    border-radius: 6px;
    font-size: 12px;
  }

  .compare-line.is-winner {
    background: var(--color-bb-ok-soft);
    color: var(--color-bb-ok-text);
  }

  .compare-line.is-shadowed {
    background: var(--color-bb-run-soft);
    color: var(--color-bb-run-text);
  }

  .path-copy {
    font-size: 12px;
    color: var(--color-bb-ink-secondary);
    overflow-wrap: anywhere;
  }

  .orphan-reason {
    font-size: 12px;
    color: var(--color-bb-danger-text);
  }

  .anomaly-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding-top: 4px;
  }
</style>
