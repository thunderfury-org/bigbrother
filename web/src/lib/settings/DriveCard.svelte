<script lang="ts">
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Save from '@lucide/svelte/icons/save';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type { DriveAuthStatus } from '../api';
  import {
    driveAuthStatusMeta,
    driveProviderLabel,
    type DriveAuthSlot,
    type DriveDraft,
  } from '../settingsState';
  import DriveAuthSection from './DriveAuthSection.svelte';
  import DriveProviderFields from './DriveProviderFields.svelte';
  import './settings.css';

  interface Props {
    draft: DriveDraft;
    index: number;
    total: number;
    dirty: boolean;
    anyDriveDirty: boolean;
    saving: boolean;
    deleting: boolean;
    reordering: boolean;
    disabled?: boolean;
    sectionError: string;
    fieldErrors: Record<string, string>;
    authSlot?: DriveAuthSlot;
    onAuthAction: (action: 'test' | 'reauthorize' | 'clear') => void;
    onQrStatus?: (status: DriveAuthStatus | null, confirmed: boolean) => void | Promise<void>;
    onMove: (direction: 'up' | 'down') => void;
    onDelete: () => void;
    onSubmit: (e: SubmitEvent) => void;
    onReset: () => void;
  }

  let {
    draft = $bindable(),
    index,
    total,
    dirty,
    anyDriveDirty,
    saving,
    deleting,
    reordering,
    disabled = false,
    sectionError,
    fieldErrors,
    authSlot,
    onAuthAction,
    onQrStatus,
    onMove,
    onDelete,
    onSubmit,
    onReset,
  }: Props = $props();

  let confirmingDelete = $state(false);

  $effect(() => {
    if (deleting || disabled || saving) {
      confirmingDelete = false;
    }
  });

  const driveLabel = $derived(draft.name.trim() || draft.drive_id);
  const driveAuth = $derived(authSlot?.status ?? null);
  const authMeta = $derived(driveAuth ? driveAuthStatusMeta(driveAuth.status) : null);
  const controlsDisabled = $derived(disabled || saving || deleting || reordering);
  const reorderLocked = $derived(controlsDisabled || anyDriveDirty);
</script>

<div
  class="s-surface drive-card"
  class:is-highlighted={dirty}
  data-testid={`drive-card-${draft.drive_id}`}
>
  <header class="drive-card-header">
    <div class="drive-card-identity">
      <div class="drive-card-title-row">
        <span class="drive-rank mono tabular-nums">#{index + 1}</span>
        <h4 class="drive-card-name">{driveLabel}</h4>
        <span class="s-pill">{driveProviderLabel(draft.provider)}</span>
        <code class="s-pill mono">{draft.drive_id}</code>
        <span class="s-pill" class:is-live={draft.enabled} class:is-readonly={!draft.enabled}>
          {draft.enabled ? '已启用' : '已停用'}
        </span>
        {#if authMeta}
          <span
            class="s-pill"
            class:is-live={authMeta.tone === 'ok'}
            class:is-warn={authMeta.tone === 'warn'}
            class:is-danger={authMeta.tone === 'danger'}
            class:is-readonly={authMeta.tone === 'muted'}
          >
            <span class="s-pill-dot" aria-hidden="true"></span>
            <span>{authMeta.label}</span>
          </span>
        {/if}
        {#if dirty}
          <span class="s-pill is-dirty">未保存</span>
        {/if}
      </div>
    </div>

    <div class="drive-card-actions">
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={reorderLocked || index === 0}
        title={anyDriveDirty ? '请先保存或放弃未保存更改后再调整顺序' : '上移优先级'}
        aria-label="上移优先级"
        onclick={() => onMove('up')}
      >
        <ArrowUp size={13} />
        <span>上移</span>
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={reorderLocked || index >= total - 1}
        title={anyDriveDirty ? '请先保存或放弃未保存更改后再调整顺序' : '下移优先级'}
        aria-label="下移优先级"
        onclick={() => onMove('down')}
      >
        <ArrowDown size={13} />
        <span>下移</span>
      </button>

      {#if confirmingDelete}
        <button
          type="button"
          class="btn btn-danger btn-sm"
          disabled={controlsDisabled}
          onclick={() => {
            confirmingDelete = false;
            onDelete();
          }}
        >
          <Trash2 size={13} />
          <span>{deleting ? '删除中...' : '确认删除'}</span>
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={controlsDisabled}
          onclick={() => (confirmingDelete = false)}
        >
          取消
        </button>
      {:else}
        <button
          type="button"
          class="btn btn-danger-ghost btn-sm"
          disabled={controlsDisabled}
          aria-label="删除网盘"
          onclick={() => (confirmingDelete = true)}
        >
          <Trash2 size={13} />
          <span>删除</span>
        </button>
      {/if}
    </div>
  </header>

  <DriveAuthSection
    driveId={draft.drive_id}
    {driveLabel}
    provider={draft.provider}
    {dirty}
    {controlsDisabled}
    {authSlot}
    {authMeta}
    {onAuthAction}
    {onQrStatus}
  />

  <form
    class="compartment-form"
    aria-label={`${driveLabel} 凭据`}
    aria-busy={disabled || saving || undefined}
    novalidate
    onsubmit={onSubmit}
  >
    <fieldset class="s-fieldset" disabled={disabled || deleting || reordering}>
      <div class="compartment-body">
        <div class="compartment-head">
          <h5 class="compartment-title">目录与凭据</h5>
          <span class="compartment-note">变更鉴权信息将自动刷新该网盘缓存</span>
        </div>

        {#if sectionError}
          <div class="banner banner-error compartment-banner">{sectionError}</div>
        {/if}

        <DriveProviderFields
          bind:draft
          {fieldErrors}
          disabled={disabled || deleting || reordering}
          idPrefix={`drive-${draft.drive_id}`}
          isCreate={false}
        />
      </div>

      <div class="s-surface-footer">
        <div class="s-footer-right">
          {#if dirty}
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={disabled || saving}
              onclick={onReset}
            >
              <RotateCcw size={14} />
              <span>放弃修改</span>
            </button>
          {/if}
          <button
            type="submit"
            class={dirty ? 'btn btn-primary btn-sm' : 'btn s-btn-muted btn-sm'}
            disabled={disabled || !dirty || saving}
          >
            <Save size={14} />
            <span>{saving ? '保存中...' : '保存更改'}</span>
          </button>
        </div>
      </div>
    </fieldset>
  </form>
</div>

<style>
  .drive-card-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 14px;
    padding: 16px 20px;
    background: rgba(10, 14, 20, 0.45);
    border-bottom: 1px solid var(--color-bb-line);
  }

  .drive-card-identity {
    min-width: 0;
    flex: 1;
  }

  .drive-card-title-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
  }

  .drive-rank {
    font-size: 12px;
    font-weight: 700;
    color: #34d399;
    padding: 2px 6px;
    border-radius: 5px;
    background: rgba(16, 185, 129, 0.12);
    border: 1px solid rgba(16, 185, 129, 0.25);
  }

  .drive-card-name {
    margin: 0;
    font-size: 14.5px;
    font-weight: 650;
    color: #ffffff;
  }

  .drive-card-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .compartment-form {
    padding: 0;
    border-top: 1px solid var(--color-bb-line);
  }

  .compartment-body {
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .compartment-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .compartment-title {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
    color: #f8fafc;
  }

  .compartment-note {
    font-size: 12px;
    color: var(--color-bb-subtle);
  }

  .compartment-banner {
    margin-bottom: 0;
  }

  @media (max-width: 640px) {
    .drive-card-header,
    .compartment-body {
      padding: 14px 16px;
    }
  }
</style>
