<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import type { DriveAuthStatus } from '../api';
  import {
    type DriveAuthMap,
    type DriveDraft,
    type DriveModalTarget,
    type SectionReloadBadge,
  } from '../settingsState';
  import DriveCard from './DriveCard.svelte';
  import DriveEditorDialog from './DriveEditorDialog.svelte';
  import './settings.css';

  interface Props {
    driveDrafts: DriveDraft[];
    activeDriveModal: DriveModalTarget | null;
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
    createDirty: boolean;
    creatingDrive: boolean;
    createError: string;
    createFieldErrors: Record<string, string>;
    onOpenDriveModal: (target: DriveModalTarget) => void;
    onCloseDriveModal: (discardDirty?: boolean) => void;
    onOpenCreate: () => void;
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
    activeDriveModal,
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
    createDirty,
    creatingDrive,
    createError,
    createFieldErrors,
    onOpenDriveModal,
    onCloseDriveModal,
    onOpenCreate,
    onSubmitCreate,
    onAuthAction,
    onQrStatus,
    onMoveDrive,
    onDeleteDrive,
    onSubmitDrive,
    onResetDrive,
  }: Props = $props();
</script>

<section id="section-drives" class="drives-root">
  <div class="s-surface drives-toolbar">
    <header class="s-card-head drives-toolbar-head">
      <div class="s-card-head-main">
        <div class="s-card-title-row">
          <h3 class="s-card-title">已配置网盘</h3>
          <span
            class="s-pill"
            class:is-live={badge.kind === 'live'}
            class:is-warn={badge.kind === 'restart'}
          >
            {badge.label}
          </span>
          <span class="s-pill tabular-nums">{driveDrafts.length} 个网盘</span>
          {#if anyDriveDirty}
            <span class="s-pill is-dirty">存在未保存修改</span>
          {/if}
        </div>
        <p class="s-card-desc">
          {#if anyDriveDirty}
            存在未保存更改，请先在对应编辑弹框内保存或放弃后再调整网盘优先级顺序。
          {:else}
            卡片按优先级从高到低排列，多网盘重复影片保留优先级最高的来源；点击卡片「编辑与授权」打开配置弹框。
          {/if}
        </p>
      </div>

      <div class="s-card-head-right">
        <button
          type="button"
          class="btn btn-primary btn-sm"
          disabled={disabled || reorderingDrives}
          onclick={onOpenCreate}
        >
          <Plus size={14} />
          <span>添加网盘</span>
        </button>
      </div>
    </header>
  </div>

  {#if driveDrafts.length === 0}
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
    <div class="drives-card-grid" data-testid="drives-card-grid">
      {#each driveDrafts as drive, idx (drive.drive_id)}
        {@const driveId = drive.drive_id}
        <DriveCard
          draft={drive}
          index={idx}
          total={driveDrafts.length}
          dirty={Boolean(dirtyDrives[driveId])}
          {anyDriveDirty}
          saving={Boolean(savingDrives[driveId])}
          deleting={deletingDriveId === driveId}
          reordering={reorderingDrives}
          {disabled}
          authSlot={driveAuthMap[driveId]}
          onEdit={() => onOpenDriveModal(driveId)}
          onMove={(dir) => onMoveDrive(idx, dir)}
          onDelete={() => onDeleteDrive(driveId)}
        />
      {/each}
    </div>
  {/if}

  <DriveEditorDialog
    {activeDriveModal}
    bind:driveDrafts
    {dirtyDrives}
    {savingDrives}
    {deletingDriveId}
    {reorderingDrives}
    {disabled}
    {driveErrors}
    {driveFieldErrors}
    {driveAuthMap}
    bind:createDraft
    {createDirty}
    {creatingDrive}
    {createError}
    {createFieldErrors}
    onClose={onCloseDriveModal}
    {onSubmitCreate}
    {onAuthAction}
    {onQrStatus}
    {onSubmitDrive}
    {onResetDrive}
  />
</section>

<style>
  .drives-root {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .drives-toolbar-head {
    border-bottom: none;
    background: transparent;
  }

  .drives-card-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 16px;
    align-items: stretch;
  }

  .drives-empty {
    padding: 40px 24px;
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 10px;
  }

  .drives-empty-title {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .drives-empty-sub {
    margin: 0 0 6px;
    font-size: 13px;
    color: var(--color-bb-muted);
    max-width: 420px;
  }

  @media (max-width: 768px) {
    .drives-card-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
