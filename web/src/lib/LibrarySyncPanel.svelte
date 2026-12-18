<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import type { DriveConfigView, DriveSyncOutcome, LibrarySyncStatus } from './api';
  import { formatSyncStatusLabel } from './mediaDisplay';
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
    onOpenAnomalies?: (tab: 'shadowed' | 'orphans') => void;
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
    onOpenAnomalies,
  }: Props = $props();

  const enabledDrives = $derived(sortDrivesForDisplay(configuredDrives).filter((d) => d.enabled));

  const mergedDrives = $derived.by<DriveSyncOutcome[]>(() => {
    const outcomes = syncStatus?.drives ?? [];
    if (outcomes.length === 0) {
      return enabledDrives.map((d) => ({
        drive_id: d.id,
        drive_name: d.name || d.id,
        provider: d.provider,
        priority: d.priority,
        status: 'idle',
        started_at: null,
        finished_at: null,
        scanned_files: 0,
        scanned_dirs: 0,
        upserted_files: 0,
        pruned_files: 0,
        error: null,
      }));
    }
    const outcomeIds = new Set(outcomes.map((o) => o.drive_id));
    const missingEnabled: DriveSyncOutcome[] = enabledDrives
      .filter((d) => !outcomeIds.has(d.id))
      .map((d) => ({
        drive_id: d.id,
        drive_name: d.name || d.id,
        provider: d.provider,
        priority: d.priority,
        status: 'idle',
        started_at: null,
        finished_at: null,
        scanned_files: 0,
        scanned_dirs: 0,
        upserted_files: 0,
        pruned_files: 0,
        error: null,
      }));
    return [...outcomes, ...missingEnabled];
  });

  const overallStatus = $derived(syncStatus?.status ?? 'idle');
  const hasDriveFailure = $derived(mergedDrives.some((d) => d.status === 'failed'));
  const conflictCount = $derived(
    syncStatus?.conflict_count ?? syncStatus?.conflicts?.length ?? 0,
  );
  const shadowedCount = $derived(syncStatus?.shadowed_count ?? conflictCount);
  const orphanCount = $derived(syncStatus?.orphan_count ?? 0);
  const hasAnomalies = $derived(
    conflictCount > 0 ||
      shadowedCount > 0 ||
      orphanCount > 0 ||
      (syncStatus?.conflicts?.length ?? 0) > 0,
  );
  const showExpandedBanner = $derived(
    overallStatus === 'running' || overallStatus === 'failed' || hasDriveFailure,
  );

  function formatSyncTime(value: string | null | undefined): string {
    if (!value) return '';
    const parsed = new Date(value);
    if (Number.isNaN(parsed.getTime())) return value;
    return parsed.toLocaleString('zh-CN', { hour12: false });
  }

  function targetDriveLabel(driveId: string): string {
    return (
      configuredDrives.find((d) => d.id === driveId)?.name.trim() ||
      mergedDrives.find((d) => d.drive_id === driveId)?.drive_name.trim() ||
      driveId
    );
  }

  function providerOf(outcome: DriveSyncOutcome): string {
    const provider =
      outcome.provider ?? configuredDrives.find((d) => d.id === outcome.drive_id)?.provider;
    return provider ? driveProviderLabel(provider) : '';
  }

  function strmSummary(status: LibrarySyncStatus): string {
    const base = `新建 ${status.created} · 更新 ${status.modified} · 删除 ${status.deleted} · 未变化 ${status.unchanged}`;
    if ((status.skipped_unmatched ?? 0) > 0) {
      return `${base} · 跳过未匹配 ${status.skipped_unmatched}`;
    }
    return base;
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

{#if syncStatus || mergedDrives.length > 0}
  <section class="panel sync-panel" aria-label="多网盘同步状态">
    <div class="sync-strip-head">
      <div class="sync-strip-title">
        <span class="panel-title">多盘同步态势</span>
        <span
          class="status"
          class:status-running={overallStatus === 'running'}
          class:status-succeeded={overallStatus === 'succeeded'}
          class:status-failed={overallStatus === 'failed'}
          class:status-skipped={overallStatus === 'idle'}
        >
          <span class="pulse-dot"></span>
          {formatSyncStatusLabel(overallStatus)}
        </span>
        {#if syncStatus?.target_drive_id}
          <span class="tag">单盘：{targetDriveLabel(syncStatus.target_drive_id)}</span>
        {/if}
        {#if syncStatus && overallStatus === 'succeeded'}
          <span class="sync-strm-inline">
            <span class="summary-kicker">本地 STRM 变更：</span>
            <span class="mono">{strmSummary(syncStatus)}</span>
          </span>
        {/if}
      </div>
      {#if syncStatus?.finished_at || syncStatus?.started_at}
        <span class="cell-sub mono">
          {formatSyncTime(syncStatus.finished_at ?? syncStatus.started_at)}
        </span>
      {/if}
    </div>

    {#if showExpandedBanner}
      <div class="sync-strm-summary">
        {#if overallStatus === 'running'}
          <span>
            正在同步{syncStatus?.target_drive_id
              ? `「${targetDriveLabel(syncStatus.target_drive_id)}」`
              : '全部启用网盘'}{syncStatus?.started_at
              ? `（开始于 ${formatSyncTime(syncStatus.started_at)}）`
              : '…'}
          </span>
        {:else if overallStatus === 'failed'}
          <div class="banner banner-error" style="margin-bottom: 0; width: 100%;">
            同步失败：{syncStatus?.error || '未知错误'}
          </div>
        {:else if hasDriveFailure}
          <div class="banner banner-error" style="margin-bottom: 0; width: 100%;">
            部分网盘同步失败，请检查下方对应网盘错误信息。
          </div>
        {/if}
      </div>
    {/if}

    {#if mergedDrives.length > 0}
      <div class="drive-strip-grid">
        {#each mergedDrives as outcome (outcome.drive_id)}
          {@const providerLabel = providerOf(outcome)}
          {@const driveTime = formatSyncTime(outcome.finished_at ?? outcome.started_at)}
          <div class="drive-outcome-card" data-testid={`sync-drive-${outcome.drive_id}`}>
            <div class="drive-outcome-top">
              <div class="drive-outcome-title">
                <strong class="drive-outcome-name">{outcome.drive_name || outcome.drive_id}</strong>
                {#if providerLabel}
                  <span class="tag">{providerLabel}</span>
                {/if}
                <span class="tag mono">优先级 {outcome.priority}</span>
                <span
                  class="status"
                  class:status-running={outcome.status === 'running'}
                  class:status-succeeded={outcome.status === 'succeeded'}
                  class:status-failed={outcome.status === 'failed'}
                  class:status-skipped={outcome.status === 'idle'}
                >
                  <span class="pulse-dot"></span>
                  {outcome.status === 'succeeded'
                    ? '成功'
                    : outcome.status === 'failed'
                      ? '失败'
                      : outcome.status === 'running'
                        ? '同步中'
                        : '待同步'}
                </span>
              </div>
              <button
                type="button"
                class="btn btn-ghost btn-sm shrink-0 whitespace-nowrap"
                disabled={syncing}
                onclick={() => onSyncSingleDrive(outcome.drive_id)}
              >
                <RefreshCw size={12} />
                <span>仅同步此盘</span>
              </button>
            </div>

            {#if outcome.status !== 'idle' || outcome.scanned_files > 0}
              <div class="drive-outcome-metrics mono">
                <span>扫描 {outcome.scanned_files} 文件</span>
                {#if outcome.scanned_dirs !== undefined && outcome.scanned_dirs > 0}
                  <span>{outcome.scanned_dirs} 目录</span>
                {/if}
                <span>入库 {outcome.upserted_files}</span>
                <span>清理 {outcome.pruned_files}</span>
                {#if driveTime}
                  <span class="drive-time">{driveTime}</span>
                {/if}
              </div>
            {:else}
              <div class="drive-outcome-metrics">
                <span>暂无同步记录</span>
              </div>
            {/if}

            {#if outcome.error}
              <p class="drive-outcome-error">{outcome.error}</p>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </section>
{/if}

{#if hasAnomalies}
  <section class="banner banner-warn conflict-strip" aria-label="跨网盘重复文件冲突">
    <AlertTriangle size={16} class="shrink-0 mt-0.5" />
    <div class="conflict-strip-body">
      <div class="conflict-strip-headline">
        {#if conflictCount > 0 || shadowedCount > 0}
          <strong>检测到 {Math.max(conflictCount, shadowedCount)} 处跨网盘重复文件冲突</strong>
        {/if}
        {#if orphanCount > 0}
          <strong>另有 {orphanCount} 个孤立异常文件</strong>
        {/if}
      </div>
      <p class="conflict-strip-note">
        已按网盘优先级与文件规格自动保留本地 1:1 绑定，不会自动删除远程网盘中的重复文件。
      </p>
    </div>
    {#if onOpenAnomalies}
      <button
        type="button"
        class="btn btn-ghost btn-sm shrink-0"
        onclick={() => onOpenAnomalies(shadowedCount > 0 ? 'shadowed' : 'orphans')}
      >
        查看异常治理
      </button>
    {/if}
  </section>
{/if}

<style>
  .sync-confirm-panel {
    border-color: var(--color-bb-mark-border);
    background: var(--color-bb-mark-soft);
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

  .sync-panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 20px;
  }

  .sync-strip-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }

  .sync-strip-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .sync-strm-inline {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .sync-strm-summary {
    font-size: 12px;
    color: var(--color-bb-muted);
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .summary-kicker {
    font-weight: 600;
    color: var(--color-bb-ink-secondary);
  }

  .drive-strip-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 10px;
  }

  .drive-outcome-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .drive-outcome-top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .drive-outcome-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    min-width: 0;
  }

  .drive-outcome-name {
    font-size: 13px;
    color: var(--color-bb-ink-strong);
  }

  .drive-outcome-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .drive-time {
    margin-left: auto;
    color: var(--color-bb-subtle);
  }

  .drive-outcome-error {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-danger-text);
    overflow-wrap: anywhere;
  }

  .conflict-strip {
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
  }

  .conflict-strip-body {
    flex: 1;
    min-width: 220px;
  }

  .conflict-strip-headline {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    font-size: 13px;
  }

  .conflict-strip-note {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--color-bb-run-text);
  }
</style>
