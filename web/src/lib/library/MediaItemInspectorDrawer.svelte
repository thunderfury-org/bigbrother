<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import {
    ApiError,
    cleanupOrphanDriveFile,
    deleteLibraryEpisode,
    deleteLibraryItem,
    deleteLibrarySeason,
    deleteShadowedDriveFile,
    getLibraryItemDetail,
    type MediaItemDetailView,
  } from '../api';
  import { formatSize } from '../importDisplay';
  import {
    formatDriveBadge,
    formatEpisodeCode,
    formatMediaTypeLabel,
  } from '../mediaDisplay';
  import Skeleton from '../Skeleton.svelte';
  import { toasts } from '../toast.svelte';
  import LibraryFileCard from './LibraryFileCard.svelte';

  interface Props {
    open: boolean;
    itemId: number | null;
    onClose: () => void;
    onChanged: () => Promise<void> | void;
  }

  let { open, itemId, onClose, onChanged }: Props = $props();

  let loading = $state(false);
  let loadError = $state('');
  let detail = $state<MediaItemDetailView | null>(null);
  let expandedSeasons = $state(new Set<number>());

  let confirmDeleteItem = $state(false);
  let deletingItem = $state(false);
  let confirmDeleteSeason = $state<number | null>(null);
  let deletingSeason = $state<number | null>(null);
  let confirmDeleteEpisode = $state<string | null>(null);
  let deletingEpisode = $state<string | null>(null);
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

  function resetConfirmStates() {
    confirmDeleteItem = false;
    confirmDeleteSeason = null;
    confirmDeleteEpisode = null;
    confirmOrphanAction = null;
  }

  async function fetchDetail(targetId: number, preserveExpanded = false) {
    const seq = ++fetchSeq;
    if (!preserveExpanded) loading = true;
    loadError = '';
    try {
      const next = await getLibraryItemDetail(targetId);
      if (seq !== fetchSeq) return;
      detail = next;
      if (!preserveExpanded) {
        if (next.seasons.length <= 2) {
          expandedSeasons = new Set(next.seasons.map((s) => s.season_number));
        } else if (next.seasons.length > 0) {
          expandedSeasons = new Set([next.seasons[0].season_number]);
        } else {
          expandedSeasons = new Set();
        }
      }
    } catch (err) {
      if (seq !== fetchSeq) return;
      if (err instanceof ApiError && err.status === 404 && preserveExpanded) {
        // Item was pruned automatically after last season/episode deletion.
        detail = null;
        onClose();
        return;
      }
      detail = null;
      loadError = err instanceof ApiError ? `读取媒体详情失败: ${err.body}` : String(err);
    } finally {
      if (seq === fetchSeq && !preserveExpanded) {
        loading = false;
      }
    }
  }

  $effect(() => {
    if (open && itemId != null) {
      resetConfirmStates();
      void fetchDetail(itemId, false);
    } else if (!open) {
      detail = null;
      loadError = '';
      resetConfirmStates();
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

  function toggleSeason(seasonNumber: number) {
    const next = new Set(expandedSeasons);
    if (next.has(seasonNumber)) {
      next.delete(seasonNumber);
    } else {
      next.add(seasonNumber);
    }
    expandedSeasons = next;
  }

  async function handleDeleteItem() {
    if (!detail || deletingItem) return;
    deletingItem = true;
    try {
      await deleteLibraryItem(detail.media_item_id);
      toasts.success(`已删除「${detail.title}」及关联网盘和本地文件`);
      await onChanged();
      onClose();
    } catch (err) {
      toasts.error(err instanceof ApiError ? `删除失败: ${err.body}` : String(err));
    } finally {
      deletingItem = false;
      confirmDeleteItem = false;
    }
  }

  async function handleDeleteSeason(seasonNumber: number) {
    if (!detail || deletingSeason != null) return;
    deletingSeason = seasonNumber;
    try {
      await deleteLibrarySeason(detail.media_item_id, seasonNumber);
      toasts.success(`已删除「${detail.title}」第 ${seasonNumber} 季`);
      confirmDeleteSeason = null;
      await onChanged();
      await fetchDetail(detail.media_item_id, true);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `删除整季失败: ${err.body}` : String(err));
    } finally {
      deletingSeason = null;
    }
  }

  async function handleDeleteEpisode(seasonNumber: number, episodeNumber: number) {
    if (!detail || deletingEpisode != null) return;
    const key = `${seasonNumber}-${episodeNumber}`;
    deletingEpisode = key;
    try {
      await deleteLibraryEpisode(detail.media_item_id, seasonNumber, episodeNumber);
      toasts.success(
        `已删除 ${detail.title} ${formatEpisodeCode(seasonNumber, episodeNumber)}`,
      );
      confirmDeleteEpisode = null;
      await onChanged();
      await fetchDetail(detail.media_item_id, true);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `删除单集失败: ${err.body}` : String(err));
    } finally {
      deletingEpisode = null;
    }
  }

  async function handleDeleteShadowed(driveFileId: number) {
    if (!detail || deletingShadowedId != null) return;
    deletingShadowedId = driveFileId;
    try {
      await deleteShadowedDriveFile(driveFileId);
      toasts.success('已清理重复源文件');
      await onChanged();
      await fetchDetail(detail.media_item_id, true);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `清理重复文件失败: ${err.body}` : String(err));
    } finally {
      deletingShadowedId = null;
    }
  }

  async function handleCleanupOrphan(driveFileId: number, dbOnly: boolean) {
    if (!detail || cleaningOrphanId != null) return;
    cleaningOrphanId = driveFileId;
    try {
      await cleanupOrphanDriveFile(driveFileId, dbOnly);
      toasts.success(dbOnly ? '已移除孤立记录' : '已移入网盘回收站并清理记录');
      confirmOrphanAction = null;
      await onChanged();
      await fetchDetail(detail.media_item_id, true);
    } catch (err) {
      toasts.error(err instanceof ApiError ? `清理孤立文件失败: ${err.body}` : String(err));
    } finally {
      cleaningOrphanId = null;
    }
  }

  function tmdbUrl(view: MediaItemDetailView): string {
    return `https://www.themoviedb.org/${view.media_type === 'movie' ? 'movie' : 'tv'}/${view.tmdb_id}`;
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
  <div
    class="drawer-backdrop"
    role="presentation"
    use:portal
    onclick={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}
  >
    <div
      class="drawer drawer-wide"
      role="dialog"
      aria-modal="true"
      aria-label="媒体详情检查器"
      tabindex="-1"
    >
      <header class="drawer-header">
        <div class="inspector-head-main">
          {#if detail}
            <div class="inspector-kicker">
              <span
                class="poster-badge is-static"
                class:badge-movie={detail.media_type === 'movie'}
                class:badge-tv={detail.media_type === 'tv'}
              >
                {formatMediaTypeLabel(detail.media_type)}
              </span>
              {#if detail.year}
                <span class="mono cell-sub">{detail.year}</span>
              {/if}
              <a
                class="media-tmdb inline-flex items-center gap-1"
                href={tmdbUrl(detail)}
                target="_blank"
                rel="noopener noreferrer"
              >
                <span>TMDB #{detail.tmdb_id}</span>
                <ExternalLink size={12} />
              </a>
            </div>
            <h2 class="drawer-title">{detail.title}</h2>
            {#if detail.original_title && detail.original_title !== detail.title}
              <p class="cell-sub inspector-sub">{detail.original_title}</p>
            {/if}
          {:else}
            <h2 class="drawer-title">媒体详情检查器</h2>
          {/if}
        </div>
        <button type="button" class="drawer-close" aria-label="关闭检查器" onclick={onClose}>
          <X size={16} />
        </button>
      </header>

      <div class="drawer-body">
        {#if loading}
          <div class="detail-grid">
            <Skeleton width="70%" height="22px" />
            <Skeleton width="100%" height="80px" />
            <Skeleton width="100%" height="140px" />
          </div>
        {:else if loadError}
          <div class="banner banner-error">{loadError}</div>
        {:else if detail}
          <div class="inspector-stack">
            <section class="inspector-summary-card">
              <div class="summary-meta-grid">
                <div>
                  <span class="detail-label">本地目录路径</span>
                  <div class="mono cell-sub">{detail.library_dir_rel_path}</div>
                </div>
                <div>
                  <span class="detail-label">累计占用体积</span>
                  <div class="mono summary-size">{formatSize(detail.total_size)}</div>
                </div>
              </div>

              {#if detail.drives.length > 0}
                <div class="summary-drives">
                  <span class="detail-label">关联网盘</span>
                  <div class="drive-badges">
                    {#each detail.drives as badge (badge.drive_id)}
                      <span class="tag">{formatDriveBadge(badge)}</span>
                    {/each}
                  </div>
                </div>
              {/if}

              <div class="summary-actions">
                {#if confirmDeleteItem}
                  <div class="danger-confirm-inline">
                    <span class="danger-copy">
                      将删除所有关联网盘源文件及本地 STRM 目录，确定删除整部媒体？
                    </span>
                    <div class="confirm-actions">
                      <button
                        type="button"
                        class="btn btn-danger btn-sm"
                        disabled={deletingItem}
                        onclick={() => void handleDeleteItem()}
                      >
                        <Trash2 size={12} />
                        <span>{deletingItem ? '正在删除…' : '确认删除整部'}</span>
                      </button>
                      <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        disabled={deletingItem}
                        onclick={() => {
                          confirmDeleteItem = false;
                        }}
                      >
                        取消
                      </button>
                    </div>
                  </div>
                {:else}
                  <button
                    type="button"
                    class="btn btn-danger-ghost btn-sm"
                    onclick={() => {
                      confirmDeleteItem = true;
                    }}
                  >
                    <Trash2 size={13} />
                    <span>删除整部条目</span>
                  </button>
                {/if}
              </div>
            </section>

            {#if detail.media_type === 'movie'}
              <section class="inspector-section" aria-label="电影文件明细">
                <h3 class="inspector-section-title">文件明细（{detail.movie_files.length}）</h3>
                {#if detail.movie_files.length === 0}
                  <p class="cell-sub">暂无已绑定的本地文件记录</p>
                {:else}
                  <div class="files-stack">
                    {#each detail.movie_files as file (file.library_file_id)}
                      <LibraryFileCard
                        {file}
                        {deletingShadowedId}
                        onDeleteShadowed={handleDeleteShadowed}
                      />
                    {/each}
                  </div>
                {/if}
              </section>
            {:else}
              <section class="inspector-section" aria-label="剧集分季与单集明细">
                <h3 class="inspector-section-title">分季与单集（{detail.seasons.length} 季）</h3>
                {#if detail.seasons.length === 0}
                  <p class="cell-sub">暂无分季记录</p>
                {:else}
                  <div class="seasons-stack">
                    {#each detail.seasons as season (season.id)}
                      {@const isExpanded = expandedSeasons.has(season.season_number)}
                      <div class="season-card" data-testid={`inspector-season-${season.season_number}`}>
                        <div class="season-head">
                          <button
                            type="button"
                            class="season-toggle"
                            onclick={() => toggleSeason(season.season_number)}
                            aria-expanded={isExpanded}
                          >
                            {#if isExpanded}
                              <ChevronDown size={15} />
                            {:else}
                              <ChevronRight size={15} />
                            {/if}
                            <strong>第 {season.season_number} 季</strong>
                            <span class="tag mono">{season.episodes.length} 集</span>
                          </button>
                          <div class="season-actions">
                            {#if confirmDeleteSeason === season.season_number}
                              <button
                                type="button"
                                class="btn btn-danger btn-sm"
                                disabled={deletingSeason === season.season_number}
                                onclick={() => void handleDeleteSeason(season.season_number)}
                              >
                                <Trash2 size={12} />
                                <span>
                                  {deletingSeason === season.season_number ? '删除中…' : '确认删季'}
                                </span>
                              </button>
                              <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={deletingSeason === season.season_number}
                                onclick={() => {
                                  confirmDeleteSeason = null;
                                }}
                              >
                                取消
                              </button>
                            {:else}
                              <button
                                type="button"
                                class="btn btn-danger-ghost btn-sm"
                                onclick={() => {
                                  confirmDeleteSeason = season.season_number;
                                }}
                              >
                                <Trash2 size={12} />
                                <span>删除整季</span>
                              </button>
                            {/if}
                          </div>
                        </div>

                        {#if isExpanded}
                          <div class="episodes-stack">
                            {#each season.episodes as episode (episode.id)}
                              {@const epCode = formatEpisodeCode(
                                episode.season_number,
                                episode.episode_number,
                                episode.second_episode_number,
                              )}
                              {@const epKey = `${episode.season_number}-${episode.episode_number}`}
                              <div
                                class="episode-block"
                                data-testid={`inspector-episode-${epKey}`}
                              >
                                <div class="episode-head">
                                  <span class="episode-code mono">{epCode}</span>
                                  <div class="episode-actions">
                                    {#if confirmDeleteEpisode === epKey}
                                      <button
                                        type="button"
                                        class="btn btn-danger btn-sm"
                                        disabled={deletingEpisode === epKey}
                                        onclick={() =>
                                          void handleDeleteEpisode(
                                            episode.season_number,
                                            episode.episode_number,
                                          )}
                                      >
                                        <Trash2 size={12} />
                                        <span>
                                          {deletingEpisode === epKey ? '删除中…' : '确认删集'}
                                        </span>
                                      </button>
                                      <button
                                        type="button"
                                        class="btn btn-ghost btn-sm"
                                        disabled={deletingEpisode === epKey}
                                        onclick={() => {
                                          confirmDeleteEpisode = null;
                                        }}
                                      >
                                        取消
                                      </button>
                                    {:else}
                                      <button
                                        type="button"
                                        class="btn btn-danger-ghost btn-sm"
                                        onclick={() => {
                                          confirmDeleteEpisode = epKey;
                                        }}
                                      >
                                        <Trash2 size={12} />
                                        <span>删除单集</span>
                                      </button>
                                    {/if}
                                  </div>
                                </div>
                                <div class="files-stack">
                                  {#each episode.files as file (file.library_file_id)}
                                    <LibraryFileCard
                                      {file}
                                      {deletingShadowedId}
                                      onDeleteShadowed={handleDeleteShadowed}
                                    />
                                  {/each}
                                </div>
                              </div>
                            {/each}
                          </div>
                        {/if}
                      </div>
                    {/each}
                  </div>
                {/if}
              </section>
            {/if}

            {#if detail.orphaned_files.length > 0}
              <section class="inspector-section orphan-section" aria-label="关联孤立异常文件">
                <h3 class="inspector-section-title orphan-title">
                  <AlertTriangle size={15} />
                  <span>未绑定到本地 STRM 的孤立文件（{detail.orphaned_files.length}）</span>
                </h3>
                <div class="orphan-list">
                  {#each detail.orphaned_files as orphan (orphan.drive_file_id)}
                    <div class="orphan-card">
                      <div class="orphan-top">
                        <strong>{orphan.drive_name}</strong>
                        <span class="mono cell-sub">{formatSize(orphan.size)}</span>
                      </div>
                      <div class="mono orphan-path">{orphan.remote_path}</div>
                      {#if orphan.orphaned_reason}
                        <div class="orphan-reason">原因：{orphan.orphaned_reason}</div>
                      {/if}
                      <div class="orphan-actions">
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
                    </div>
                  {/each}
                </div>
              </section>
            {/if}
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .inspector-head-main {
    min-width: 0;
    flex: 1;
  }

  .inspector-kicker {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 4px;
  }

  .inspector-sub {
    margin: 2px 0 0;
  }

  .inspector-stack {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .inspector-summary-card {
    padding: 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-panel);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .summary-meta-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 12px;
    align-items: start;
  }

  .summary-size {
    font-size: 14px;
    font-weight: 700;
    color: var(--color-bb-ink-strong);
  }

  .summary-drives .drive-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .summary-actions {
    padding-top: 8px;
    border-top: 1px solid var(--color-bb-line);
  }

  .danger-confirm-inline {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .danger-copy {
    font-size: 12px;
    color: var(--color-bb-danger-text);
  }

  .inspector-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .inspector-section-title {
    margin: 0;
    font-size: 13px;
    font-weight: 700;
    color: var(--color-bb-ink-strong);
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .files-stack,
  .seasons-stack,
  .episodes-stack,
  .orphan-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .season-card {
    border: 1px solid var(--color-bb-line);
    border-radius: 8px;
    background: var(--color-bb-surface);
    overflow: hidden;
  }

  .season-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 10px 14px;
    background: var(--color-bb-surface-subtle);
  }

  .season-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    padding: 0;
    background: none;
    color: var(--color-bb-ink-strong);
    font-size: 13px;
    cursor: pointer;
  }

  .season-actions,
  .episode-actions,
  .orphan-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .episodes-stack {
    padding: 12px;
    border-top: 1px solid var(--color-bb-line);
  }

  .episode-block {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .episode-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .episode-code {
    font-size: 13px;
    font-weight: 700;
    color: var(--color-bb-mark-text);
  }

  .orphan-section {
    padding: 12px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-danger-border);
    background: var(--color-bb-danger-soft);
  }

  .orphan-title {
    color: var(--color-bb-danger-text);
  }

  .orphan-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border-radius: 6px;
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-danger-border);
  }

  .orphan-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    color: var(--color-bb-ink-strong);
  }

  .orphan-path {
    font-size: 12px;
    color: var(--color-bb-ink-secondary);
    overflow-wrap: anywhere;
  }

  .orphan-reason {
    font-size: 12px;
    color: var(--color-bb-danger-text);
  }

  @media (max-width: 768px) {
    .summary-meta-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
