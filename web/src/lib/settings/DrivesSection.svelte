<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import type { DriveAuthStatus } from '../api';
  import type {
    DriveAuthMap,
    DriveDraft,
    SectionReloadBadge,
  } from '../settingsState';
  import DriveCard from './DriveCard.svelte';
  import DriveCreatePanel from './DriveCreatePanel.svelte';
  import './settings.css';

  interface Props {
    driveDrafts: DriveDraft[];
    badge: SectionReloadBadge;
    anyDriveDirty: boolean;
    dirtyDrives: Record<string, boolean>;
    savingDrives: Record<string, boolean>;
    deletingDriveId: string | null;
    reorderingDrives: boolean;
    disabled?: boolean;
    driveErrors: Record<string, string>;
    driveFieldErrors: Record<string, Record<string, string>>;
    driveAuthMap: DriveAuthMap;
    createDraft: DriveDraft | null;
    creatingDrive: boolean;
    createError: string;
    createFieldErrors: Record<string, string>;
    onOpenCreate: () => void;
    onCancelCreate: () => void;
    onSubmitCreate: (e: SubmitEvent) => void;
    onAuthAction: (driveId: string, action: 'test' | 'reauthorize' | 'clear') => void;
    onQrStatus?: (
      driveId: string,
      status: DriveAuthStatus | null,
      confirmed: boolean,
    ) => void | Promise<void>;
    onMoveDrive: (index: number, direction: 'up' | 'down') => void;
    onDeleteDrive: (driveId: string) => void;
    onSubmitDrive: (driveId: string, e: SubmitEvent) => void;
    onResetDrive: (driveId: string) => void;
  }

  let {
    driveDrafts = $bindable(),
    badge,
    anyDriveDirty,
    dirtyDrives,
    savingDrives,
    deletingDriveId,
    reorderingDrives,
    disabled = false,
    driveErrors,
    driveFieldErrors,
    driveAuthMap,
    createDraft = $bindable(),
    creatingDrive,
    createError,
    createFieldErrors,
    onOpenCreate,
    onCancelCreate,
    onSubmitCreate,
    onAuthAction,
    onQrStatus,
    onMoveDrive,
    onDeleteDrive,
    onSubmitDrive,
    onResetDrive,
  }: Props = $props();
</script>

<section id="section-drives" class="s-band">
  <div class="s-meta">
    <div class="s-meta-title-row">
      <h3 class="s-meta-title">媒体网盘</h3>
    </div>
    <div class="s-meta-badges">
      <span
        class="s-pill"
        class:is-live={badge.kind === 'live'}
        class:is-warn={badge.kind === 'restart'}
      >
        {badge.label}
      </span>
      <span class="s-pill tabular-nums">{driveDrafts.length} 个网盘</span>
      {#if anyDriveDirty}
        <span class="s-pill is-dirty">未保存</span>
      {/if}
    </div>
    <p class="s-meta-desc">
      统一管理 123 云盘、115 网盘与夸克网盘媒体库，按优先级顺序合并与去重本地 STRM 目录。
    </p>
  </div>

  <div class="drives-column">
    <div class="drives-toolbar">
      <p class="drives-toolbar-note">
        {#if anyDriveDirty}
          存在未保存修改，请先保存或放弃后再调整网盘顺序。
        {:else}
          列表按优先级从高到低排列；使用上移/下移可快速重排优先级。
        {/if}
      </p>
      {#if !createDraft}
        <button
          type="button"
          class="btn btn-primary btn-sm"
          disabled={disabled || reorderingDrives}
          onclick={onOpenCreate}
        >
          <Plus size={14} />
          <span>添加网盘</span>
        </button>
      {/if}
    </div>

    {#if createDraft}
      <DriveCreatePanel
        bind:draft={createDraft}
        existingDrives={driveDrafts}
        creating={creatingDrive}
        {disabled}
        error={createError}
        fieldErrors={createFieldErrors}
        onSubmit={onSubmitCreate}
        onCancel={onCancelCreate}
      />
    {/if}

    {#if driveDrafts.length === 0 && !createDraft}
      <div class="s-surface drives-empty">
        <p class="drives-empty-title">尚未配置媒体网盘</p>
        <p class="drives-empty-sub">添加 123 云盘、115 网盘或夸克网盘后即可同步本地库与导入分享。</p>
        <button
          type="button"
          class="btn btn-primary btn-sm"
          {disabled}
          onclick={onOpenCreate}
        >
          <Plus size={14} />
          <span>立即添加网盘</span>
        </button>
      </div>
    {:else}
      <div class="drives-stack">
        {#each driveDrafts as _, idx (driveDrafts[idx].drive_id)}
          {@const driveId = driveDrafts[idx].drive_id}
          <DriveCard
            bind:draft={driveDrafts[idx]}
            index={idx}
            total={driveDrafts.length}
            dirty={Boolean(dirtyDrives[driveId])}
            {anyDriveDirty}
            saving={Boolean(savingDrives[driveId])}
            deleting={deletingDriveId === driveId}
            reordering={reorderingDrives}
            {disabled}
            sectionError={driveErrors[driveId] ?? ''}
            fieldErrors={driveFieldErrors[driveId] ?? {}}
            authSlot={driveAuthMap[driveId]}
            onAuthAction={(action) => onAuthAction(driveId, action)}
            onQrStatus={(status, confirmed) => onQrStatus?.(driveId, status, confirmed)}
            onMove={(dir) => onMoveDrive(idx, dir)}
            onDelete={() => onDeleteDrive(driveId)}
            onSubmit={(e) => onSubmitDrive(driveId, e)}
            onReset={() => onResetDrive(driveId)}
          />
        {/each}
      </div>
    {/if}
  </div>
</section>

<style>
  .drives-column {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .drives-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 14px;
    padding: 12px 16px;
    border-radius: 10px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
  }

  .drives-toolbar-note {
    margin: 0;
    font-size: 12.5px;
    color: var(--color-bb-muted);
  }

  .drives-stack {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .drives-empty {
    padding: 28px 20px;
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .drives-empty-title {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
    color: #f8fafc;
  }

  .drives-empty-sub {
    margin: 0 0 6px;
    font-size: 12.5px;
    color: var(--color-bb-muted);
  }
</style>
