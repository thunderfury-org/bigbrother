<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import type { DriveConfigView, LibrarySyncStatus } from './api';
  import { formatSize } from './importDisplay';
  import { formatConflictTarget } from './mediaDisplay';
  import { driveProviderLabel, sortDrivesForDisplay } from './settingsState';

  interface Props {
    syncStatus: LibrarySyncStatus | null;
    configuredDrives: DriveConfigView[];
    syncing: boolean;
    startingSync: boolean;
    confirmingSync: boolean;
    selectedDriveId: string;
    onSelectDriveId: (driveId: string) => void;
    onCancelConfirm: () => void;
    onConfirmSync: () => void;
    onSyncSingleDrive: (driveId: string) => void;
  }

  let {
    syncStatus,
    configuredDrives,
    syncing,
    startingSync,
    confirmingSync,
    selectedDriveId,
    onSelectDriveId,
    onCancelConfirm,
    onConfirmSync,
    onSyncSingleDrive,
  }: Props = $props();

  const enabledDrives = $derived(sortDrivesForDisplay(configuredDrives).filter((d) => d.enabled));
  const driveOutcomes = $derived(syncStatus?.drives ?? []);
  const conflicts = $derived(syncStatus?.conflicts ?? []);
  const conflictCount = $derived(syncStatus?.conflict_count ?? conflicts.length);

  function formatSyncTime(value: string | null): string {
    if (!value) return '';
    const parsed = new Date(value);
    if (Number.isNaN(parsed.getTime())) return value;
    return parsed.toLocaleString('zh-CN', { hour12: false });
  }

  function targetDriveLabel(driveId: string): string {
    return (
      configuredDrives.find((d) => d.id === driveId)?.name.trim() ||
      driveOutcomes.find((d) => d.drive_id === driveId)?.drive_name.trim() ||
      driveId
    );
  }

  function syncSummary(status: LibrarySyncStatus): string {
    const base = `新建 ${status.created} · 更新 ${status.modified} · 删除 ${status.deleted} · 未变化 ${status.unchanged}`;
    if ((status.skipped_unmatched ?? 0) > 0) {
      return `${base} · 跳过未匹配 ${status.skipped_unmatched}`;
    }
    return base;
  }

  function candidateWinnerDriveName(
    winnerDriveId: string,
    candidates: { drive_id: string; drive_name: string }[],
  ): string {
    return candidates.find((c) => c.drive_id === winnerDriveId)?.drive_name || winnerDriveId;
  }
</script>

{#if confirmingSync}
  <div class="panel sync-confirm-panel" role="region" aria-label="确认同步本地库">
    <div class="panel-header">
      <h3 class="panel-title sync-title-row">
        <RefreshCw size={16} />
        <span>确认同步本地库</span>
      </h3>
    </div>
    <p class="confirm-copy">
      将扫描已启用网盘的远程媒体目录，按优先级重新构建本地媒体数据库与 STRM/字幕映射。此操作不会删除远程网盘中的文件。
    </p>
    {#if enabledDrives.length > 0}
      <div class="sync-scope-row">
        <label class="field">
          <span class="field-label">同步范围</span>
          <select
            class="select"
            value={selectedDriveId}
            disabled={syncing}
            onchange={(e) => onSelectDriveId((e.currentTarget as HTMLSelectElement).value)}
          >
            <option value="">全部启用网盘（{enabledDrives.length} 个）</option>
            {#each enabledDrives as drive (drive.id)}
              <option value={drive.id}>
                {drive.name || drive.id}（{driveProviderLabel(drive.provider)} · 优先级 {drive.priority}）
              </option>
            {/each}
          </select>
        </label>
      </div>
    {/if}
    <div class="confirm-actions">
      <button type="button" class="btn btn-primary btn-sm" onclick={onConfirmSync} disabled={syncing}>
        <RefreshCw size={13} />
        <span>{syncing ? '同步中…' : '确认同步'}</span>
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        onclick={onCancelConfirm}
        disabled={startingSync}
      >
        取消
      </button>
    </div>
  </div>
{/if}

{#if syncStatus && (syncStatus.status !== 'idle' || driveOutcomes.length > 0 || enabledDrives.length > 0)}
  <section class="panel sync-panel" aria-label="多网盘同步状态">
    <div class="panel-header">
      <h2 class="panel-title sync-title-row">
        <span>本地库同步状态</span>
        {#if syncStatus.status === 'running'}
          <span class="status status-running"><span class="pulse-dot"></span>同步中</span>
        {:else if syncStatus.status === 'succeeded'}
          <span class="status status-succeeded"><span class="pulse-dot"></span>已完成</span>
        {:else if syncStatus.status === 'failed'}
          <span class="status status-failed"><span class="pulse-dot"></span>失败</span>
        {:else}
          <span class="status status-skipped"><span class="pulse-dot"></span>待同步</span>
        {/if}
      </h2>
      {#if syncStatus.finished_at || syncStatus.started_at}
        <span class="cell-sub mono">
          {formatSyncTime(syncStatus.finished_at ?? syncStatus.started_at)}
        </span>
      {/if}
    </div>

    {#if syncStatus.status === 'running'}
      <p class="confirm-copy">
        正在同步{syncStatus.target_drive_id
          ? `「${targetDriveLabel(syncStatus.target_drive_id)}」`
          : '全部启用网盘'}{syncStatus.started_at
          ? `，开始于 ${formatSyncTime(syncStatus.started_at)}`
          : '…'}
      </p>
    {:else if syncStatus.status === 'succeeded'}
      <p class="confirm-copy">
        {syncStatus.target_drive_id
          ? `单盘同步 · ${targetDriveLabel(syncStatus.target_drive_id)}`
          : '全盘同步'}：{syncSummary(syncStatus)}
      </p>
    {:else if syncStatus.status === 'failed'}
      <div class="banner banner-error" style="margin-bottom: 10px;">
        同步失败：{syncStatus.error || '未知错误'}
      </div>
    {:else}
      <p class="confirm-copy">尚未触发同步，可点击右上角「同步本地库」或按单个网盘增量对账。</p>
    {/if}

    {#if driveOutcomes.length > 0}
      <div class="drive-outcome-list">
        {#each driveOutcomes as outcome (outcome.drive_id)}
          <div class="drive-outcome-row" data-testid={`sync-drive-${outcome.drive_id}`}>
            <div class="drive-outcome-main">
              <div class="drive-outcome-head">
                <strong class="drive-outcome-name">{outcome.drive_name || outcome.drive_id}</strong>
                <span class="tag mono">优先级 {outcome.priority}</span>
                <span
                  class="status"
                  class:status-succeeded={outcome.status === 'succeeded'}
                  class:status-failed={outcome.status === 'failed'}
                >
                  <span class="pulse-dot"></span>
                  {outcome.status === 'succeeded' ? '成功' : '失败'}
                </span>
              </div>
              <div class="drive-outcome-metrics mono">
                <span>扫描 {outcome.scanned_files}</span>
                <span>更新 {outcome.upserted_files}</span>
                <span>清理 {outcome.pruned_files}</span>
              </div>
              {#if outcome.error}
                <p class="drive-outcome-error">{outcome.error}</p>
              {/if}
            </div>
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={syncing}
              onclick={() => onSyncSingleDrive(outcome.drive_id)}
            >
              <RefreshCw size={12} />
              <span>仅同步此盘</span>
            </button>
          </div>
        {/each}
      </div>
    {:else if enabledDrives.length > 0}
      <div class="drive-outcome-list">
        {#each enabledDrives as drive (drive.id)}
          <div class="drive-outcome-row" data-testid={`sync-drive-${drive.id}`}>
            <div class="drive-outcome-main">
              <div class="drive-outcome-head">
                <strong class="drive-outcome-name">{drive.name || drive.id}</strong>
                <span class="tag">{driveProviderLabel(drive.provider)}</span>
                <span class="tag mono">优先级 {drive.priority}</span>
              </div>
            </div>
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={syncing}
              onclick={() => onSyncSingleDrive(drive.id)}
            >
              <RefreshCw size={12} />
              <span>仅同步此盘</span>
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </section>
{/if}

{#if conflictCount > 0 || conflicts.length > 0}
  <section class="panel conflict-panel" aria-label="跨网盘重复文件冲突">
    <div class="panel-header">
      <h2 class="panel-title conflict-title">
        <AlertTriangle size={16} />
        <span>检测到 {conflictCount} 处跨网盘重复文件冲突</span>
      </h2>
    </div>
    <p class="conflict-note">
      已按网盘优先级与文件规格自动保留本地 1:1 绑定，不会自动删除远程网盘中的重复文件。
    </p>
    {#if conflicts.length > 0}
      <div class="conflict-list">
        {#each conflicts as conflict, idx (`${conflict.tmdb_id}-${conflict.file_role}-${idx}`)}
          <article class="conflict-card">
            <div class="conflict-card-head">
              <strong>{formatConflictTarget(conflict)}</strong>
              <span class="tag">
                已选用：{candidateWinnerDriveName(conflict.winner_drive_id, conflict.candidates)}
              </span>
            </div>
            <div class="conflict-winner mono">
              本地映射：{conflict.winner_logical_rel_path}（{formatSize(conflict.winner_size)}）
            </div>
            <ul class="conflict-candidates">
              {#each conflict.candidates as candidate (`${candidate.drive_id}-${candidate.remote_path}`)}
                <li class:is-winner={candidate.drive_id === conflict.winner_drive_id}>
                  <span class="candidate-badge">
                    {candidate.drive_id === conflict.winner_drive_id ? '生效中' : '未选用'}
                  </span>
                  <span class="candidate-drive">
                    {candidate.drive_name}（优先级 {candidate.drive_priority}）
                  </span>
                  <span class="mono candidate-path">{candidate.remote_path}</span>
                  <span class="mono candidate-size">{formatSize(candidate.size)}</span>
                </li>
              {/each}
            </ul>
          </article>
        {/each}
      </div>
    {/if}
  </section>
{/if}

<style>
  .sync-confirm-panel {
    border-color: rgba(16, 185, 129, 0.35);
    background: rgba(16, 185, 129, 0.06);
  }

  .sync-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin: 0;
  }

  .sync-scope-row {
    margin: 10px 0 12px;
    max-width: 420px;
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

  .drive-outcome-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 12px;
  }

  .drive-outcome-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 12px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line);
    background: rgba(10, 14, 20, 0.55);
  }

  .drive-outcome-main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    flex: 1;
  }

  .drive-outcome-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .drive-outcome-name {
    font-size: 13px;
    color: #f8fafc;
  }

  .drive-outcome-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .drive-outcome-error {
    margin: 2px 0 0;
    font-size: 12px;
    color: #fda4af;
    overflow-wrap: anywhere;
  }

  .conflict-panel {
    border-color: rgba(245, 158, 11, 0.35);
    background: rgba(245, 158, 11, 0.06);
  }

  .conflict-title {
    margin: 0;
    color: #fbbf24;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .conflict-note {
    margin: 0 0 12px;
    font-size: 13px;
    line-height: 1.55;
    color: #fde68a;
  }

  .conflict-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .conflict-card {
    padding: 12px 14px;
    border-radius: 7px;
    border: 1px solid rgba(245, 158, 11, 0.24);
    background: rgba(10, 14, 20, 0.65);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .conflict-card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    font-size: 13px;
    color: #ffffff;
  }

  .conflict-winner {
    font-size: 12px;
    color: #cbd5e1;
    overflow-wrap: anywhere;
  }

  .conflict-candidates {
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .conflict-candidates li {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    font-size: 12px;
    color: var(--color-bb-muted);
    padding: 5px 8px;
    border-radius: 5px;
    background: rgba(255, 255, 255, 0.03);
  }

  .conflict-candidates li.is-winner {
    color: #d1fae5;
    background: rgba(16, 185, 129, 0.08);
  }

  .candidate-badge {
    font-weight: 650;
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--color-bb-line);
  }

  .candidate-path {
    overflow-wrap: anywhere;
  }

  .candidate-size {
    margin-left: auto;
  }
</style>
