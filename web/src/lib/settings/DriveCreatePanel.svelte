<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import X from '@lucide/svelte/icons/x';
  import type { DriveProviderKind } from '../api';
  import {
    DEFAULT_AUTH_SERVER_BASE_URL,
    DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL,
    suggestDriveId,
    suggestDriveName,
    type DriveDraft,
  } from '../settingsState';
  import DriveProviderFields from './DriveProviderFields.svelte';
  import './settings.css';

  interface Props {
    draft: DriveDraft;
    existingDrives: readonly DriveDraft[];
    creating: boolean;
    disabled?: boolean;
    inModal?: boolean;
    error: string;
    fieldErrors: Record<string, string>;
    onSubmit: (e: SubmitEvent) => void;
    onCancel: () => void;
  }

  let {
    draft = $bindable(),
    existingDrives,
    creating,
    disabled = false,
    inModal = false,
    error,
    fieldErrors,
    onSubmit,
    onCancel,
  }: Props = $props();

  let idEdited = $state(false);
  let nameEdited = $state(false);

  function handleProviderChange(provider: DriveProviderKind) {
    draft.provider = provider;
    if (!idEdited) {
      draft.drive_id = suggestDriveId(
        provider,
        existingDrives.map((d) => d.drive_id),
      );
    }
    if (!nameEdited) {
      draft.name = suggestDriveName(provider, existingDrives);
    }
    if (provider === 'pan123' && !draft.auth_server_base_url.trim()) {
      draft.auth_server_base_url = DEFAULT_AUTH_SERVER_BASE_URL;
    }
    if (provider === 'quark' && !draft.tv_auth_server_base_url.trim()) {
      draft.tv_auth_server_base_url = DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL;
    }
  }
</script>

<form
  class={inModal ? 'create-drive-form is-modal-embedded' : 's-surface is-highlighted create-drive-form'}
  aria-label="添加网盘"
  aria-busy={disabled || creating || undefined}
  novalidate
  onsubmit={onSubmit}
>
  <fieldset class="s-fieldset" disabled={disabled || creating}>
    {#if !inModal}
      <div class="create-drive-head">
        <div>
          <h4 class="create-drive-title">新增媒体网盘</h4>
          <p class="create-drive-sub">支持同时挂载多个 123 云盘、115 网盘与夸克网盘实例；创建后可在网盘卡片中完成授权与测试。</p>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={disabled || creating}
          onclick={onCancel}
        >
          <X size={14} />
          <span>取消</span>
        </button>
      </div>
    {/if}

    <div class="s-surface-body">
      {#if error}
        <div class="banner banner-error" style="margin-bottom: 0;">{error}</div>
      {/if}

      <DriveProviderFields
        bind:draft
        {fieldErrors}
        disabled={disabled || creating}
        idPrefix="create-drive"
        isCreate={true}
        section="all"
        onProviderChange={handleProviderChange}
        onIdInput={() => (idEdited = true)}
        onNameInput={() => (nameEdited = true)}
      />
    </div>

    <div class="s-surface-footer">
      <div class="s-footer-right">
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={disabled || creating}
          onclick={onCancel}
        >
          取消
        </button>
        <button
          type="submit"
          class="btn btn-primary btn-sm"
          disabled={disabled || creating}
        >
          <Plus size={14} />
          <span>{creating ? '创建中...' : '创建网盘'}</span>
        </button>
      </div>
    </div>
  </fieldset>
</form>

<style>
  .is-modal-embedded {
    display: flex;
    flex-direction: column;
  }

  .is-modal-embedded .s-surface-body {
    padding: 0;
  }

  .is-modal-embedded .s-surface-footer {
    margin-top: 18px;
    padding: 16px 0 0;
    background: transparent;
  }

  .create-drive-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 20px;
    border-bottom: 1px solid var(--color-bb-line);
    background: var(--color-bb-mark-soft);
  }

  .create-drive-title {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
    color: var(--color-bb-ink-strong);
  }

  .create-drive-sub {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--color-bb-muted);
  }
</style>
