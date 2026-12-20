<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Save from '@lucide/svelte/icons/save';
  import X from '@lucide/svelte/icons/x';
  import type { DriveAuthStatus } from '../api';
  import {
    driveAuthStatusMeta,
    driveProviderLabel,
    isSecretFieldDirty,
    type DriveAuthMap,
    type DriveDraft,
    type DriveModalTarget,
  } from '../settingsState';
  import DriveAuthSection from './DriveAuthSection.svelte';
  import DriveCreatePanel from './DriveCreatePanel.svelte';
  import DriveProviderFields from './DriveProviderFields.svelte';
  import './settings.css';

  interface Props {
    activeDriveModal: DriveModalTarget | null;
    driveDrafts: DriveDraft[];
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
    onClose: (discardDirty?: boolean) => void;
    onSubmitCreate: (e: SubmitEvent) => void;
    onAuthAction: (driveId: string, action: 'test' | 'reauthorize' | 'clear') => void;
    onQrStatus?: (
      driveId: string,
      status: DriveAuthStatus | null,
      confirmed: boolean,
    ) => void | Promise<void>;
    onSubmitDrive: (driveId: string, e: SubmitEvent) => void;
    onResetDrive: (driveId: string) => void;
  }

  let {
    activeDriveModal,
    driveDrafts = $bindable(),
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
    onClose,
    onSubmitCreate,
    onAuthAction,
    onQrStatus,
    onSubmitDrive,
    onResetDrive,
  }: Props = $props();

  let confirmingDiscard = $state(false);
  let userCredentialToggle = $state<boolean | null>(null);
  let lastModalKey = $state<string | null>(null);

  const isCreateMode = $derived(activeDriveModal === 'new' && createDraft !== null);
  const editingIndex = $derived(
    activeDriveModal && activeDriveModal !== 'new'
      ? driveDrafts.findIndex((d) => d.drive_id === activeDriveModal)
      : -1,
  );
  const editingDraft = $derived(editingIndex !== -1 ? driveDrafts[editingIndex] : null);
  const isOpen = $derived(isCreateMode || editingDraft !== null);

  const editingId = $derived(editingDraft?.drive_id ?? '');
  const driveLabel = $derived(editingDraft ? editingDraft.name.trim() || editingDraft.drive_id : '');
  const authSlot = $derived(editingId ? driveAuthMap[editingId] : undefined);
  const driveAuth = $derived(authSlot?.status ?? null);
  const authMeta = $derived(driveAuth ? driveAuthStatusMeta(driveAuth.status) : null);

  const saving = $derived(editingId ? Boolean(savingDrives[editingId]) : false);
  const deleting = $derived(editingId ? deletingDriveId === editingId : false);
  const dirty = $derived(editingId ? Boolean(dirtyDrives[editingId]) : false);
  const sectionError = $derived(editingId ? (driveErrors[editingId] ?? '') : '');
  const fieldErrors = $derived(editingId ? (driveFieldErrors[editingId] ?? {}) : {});
  const controlsDisabled = $derived(disabled || saving || deleting || reorderingDrives);

  const isBusy = $derived(
    isCreateMode
      ? disabled || creatingDrive
      : disabled || saving || deleting || Boolean(authSlot?.busyAction),
  );
  const isDirty = $derived(isCreateMode ? createDirty : dirty);

  $effect(() => {
    if (activeDriveModal !== lastModalKey) {
      lastModalKey = activeDriveModal;
      confirmingDiscard = false;
      userCredentialToggle = null;
    }
  });

  $effect(() => {
    if (!isDirty || isBusy) {
      confirmingDiscard = false;
    }
  });

  $effect(() => {
    if (!isOpen || typeof window === 'undefined') return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        attemptClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return {
      destroy() {
        node.remove();
      },
    };
  }

  function attemptClose() {
    if (isBusy) return;
    if (isDirty) {
      confirmingDiscard = true;
      return;
    }
    onClose(false);
  }

  const credentialsConfigured = $derived.by(() => {
    if (!editingDraft) return true;
    switch (editingDraft.provider) {
      case 'pan123':
        return editingDraft.username.trim().length > 0 && editingDraft.password.status.configured;
      case 'pan115':
        return (
          editingDraft.refresh_token.status.configured || editingDraft.cookie.status.configured
        );
      case 'quark':
        return (
          editingDraft.refresh_token.status.configured || editingDraft.cookie.status.configured
        );
    }
  });

  const hasCredentialErrors = $derived(
    Boolean(
      fieldErrors.username ||
        fieldErrors.password ||
        fieldErrors.auth_server_base_url ||
        fieldErrors.client_id ||
        fieldErrors.cookie ||
        fieldErrors.refresh_token ||
        fieldErrors.device_id ||
        fieldErrors.tv_auth_server_base_url,
    ),
  );

  const hasDirtyCredentials = $derived.by(() => {
    if (!editingDraft) return false;
    switch (editingDraft.provider) {
      case 'pan123':
        return isSecretFieldDirty(editingDraft.password, false);
      case 'pan115':
        return (
          isSecretFieldDirty(editingDraft.refresh_token, true) ||
          isSecretFieldDirty(editingDraft.cookie, true)
        );
      case 'quark':
        return (
          isSecretFieldDirty(editingDraft.refresh_token, true) ||
          isSecretFieldDirty(editingDraft.cookie, true)
        );
    }
  });

  const credentialsExpanded = $derived(
    userCredentialToggle !== null
      ? userCredentialToggle
      : !credentialsConfigured ||
          hasCredentialErrors ||
          hasDirtyCredentials ||
          Boolean(sectionError),
  );

  const credentialSummaryParts = $derived.by(() => {
    if (!editingDraft) return [];
    const parts: string[] = [];
    if (editingDraft.provider === 'pan123') {
      if (editingDraft.username.trim()) parts.push(`账号 ${editingDraft.username.trim()}`);
      parts.push(editingDraft.password.status.configured ? '密码已保存' : '密码未配置');
    } else if (editingDraft.provider === 'pan115') {
      parts.push(
        editingDraft.refresh_token.status.configured ? 'Refresh Token 已保存' : 'Refresh Token 未配置',
      );
      parts.push(editingDraft.cookie.status.configured ? 'Cookie 已保存' : 'Cookie 未配置');
    } else {
      parts.push(
        editingDraft.refresh_token.status.configured ? 'TV Token 已保存' : 'TV Token 待扫码',
      );
      parts.push(editingDraft.cookie.status.configured ? 'Cookie 已保存' : 'Cookie 未配置');
    }
    return parts;
  });
</script>

{#if isOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
  <div
    class="modal-backdrop"
    role="presentation"
    use:portal
    onclick={(event) => {
      if (event.target === event.currentTarget) attemptClose();
    }}
  >
    <div
      class={isCreateMode ? 'modal drive-modal is-create' : 'modal drive-modal is-edit'}
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="drive-dialog-title"
    >
      <header class="modal-header drive-modal-header">
        {#if isCreateMode}
          <div class="drive-modal-title-group">
            <h2 id="drive-dialog-title" class="modal-title">新增媒体网盘</h2>
            <p class="drive-modal-sub">
              支持同时挂载多个 123 云盘、115 网盘与夸克网盘实例；创建后可在网盘卡片中完成授权与测试。
            </p>
          </div>
        {:else if editingDraft}
          <div class="drive-modal-title-group">
            <div class="drive-modal-title-row">
              <span class="drive-rank mono tabular-nums">#{editingIndex + 1}</span>
              <h2 id="drive-dialog-title" class="modal-title">{driveLabel}</h2>
              <span class="s-pill">{driveProviderLabel(editingDraft.provider)}</span>
              <code class="s-pill mono">{editingDraft.drive_id}</code>
              <span
                class="s-pill"
                class:is-live={editingDraft.enabled}
                class:is-readonly={!editingDraft.enabled}
              >
                {editingDraft.enabled ? '已启用' : '已停用'}
              </span>
              {#if authMeta && !authSlot?.unsupported}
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
        {/if}

        <button
          type="button"
          class="drawer-close"
          aria-label="关闭"
          disabled={isBusy}
          onclick={attemptClose}
        >
          <X size={16} />
        </button>
      </header>

      {#if confirmingDiscard}
        <div class="discard-bar" role="alert">
          <div class="discard-copy">
            <AlertTriangle size={15} />
            <span>当前网盘存在未保存更改，确定放弃修改并关闭弹框？</span>
          </div>
          <div class="discard-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onclick={() => (confirmingDiscard = false)}
            >
              继续编辑
            </button>
            <button
              type="button"
              class="btn btn-danger btn-sm"
              onclick={() => {
                confirmingDiscard = false;
                onClose(true);
              }}
            >
              放弃并关闭
            </button>
          </div>
        </div>
      {/if}

      <div class="modal-body drive-modal-body">
        {#if isCreateMode && createDraft}
          <DriveCreatePanel
            bind:draft={createDraft}
            existingDrives={driveDrafts}
            creating={creatingDrive}
            {disabled}
            inModal={true}
            error={createError}
            fieldErrors={createFieldErrors}
            onSubmit={onSubmitCreate}
            onCancel={attemptClose}
          />
        {:else if editingDraft && editingIndex !== -1}
          <div class="drive-modal-split" data-testid={`drive-modal-${editingId}`}>
            <DriveAuthSection
              driveId={editingId}
              {driveLabel}
              provider={editingDraft.provider}
              {dirty}
              {controlsDisabled}
              {authSlot}
              {authMeta}
              onAuthAction={(action) => onAuthAction(editingId, action)}
              onQrStatus={(status, confirmed) => onQrStatus?.(editingId, status, confirmed)}
            />

            <form
              class="s-surface compartment-form"
              class:is-highlighted={dirty}
              aria-label={`${driveLabel} 凭据`}
              aria-busy={disabled || saving || undefined}
              novalidate
              onsubmit={(e) => onSubmitDrive(editingId, e)}
            >
              <fieldset class="s-fieldset" disabled={disabled || deleting || reorderingDrives}>
                <header class="s-card-head">
                  <div class="s-card-head-main">
                    <h5 class="s-card-title">目录路由与凭据</h5>
                    <p class="s-card-desc">变更鉴权信息将自动刷新该网盘缓存。</p>
                  </div>
                </header>

                <div class="s-surface-body">
                  {#if sectionError}
                    <div class="banner banner-error compartment-banner">{sectionError}</div>
                  {/if}

                  <DriveProviderFields
                    bind:draft={driveDrafts[editingIndex]}
                    {fieldErrors}
                    disabled={disabled || deleting || reorderingDrives}
                    idPrefix={`drive-${editingId}`}
                    isCreate={false}
                    section="routing"
                  />

                  <div class="cred-disclosure">
                    <div class="cred-disclosure-bar">
                      <div class="cred-disclosure-meta">
                        <KeyRound size={14} class="cred-icon" />
                        <span class="cred-title">账号凭据与高级参数</span>
                        <div class="cred-summary-chips">
                          {#each credentialSummaryParts as part (part)}
                            <span class="cred-chip">{part}</span>
                          {/each}
                        </div>
                      </div>
                      <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        aria-expanded={credentialsExpanded}
                        onclick={() => (userCredentialToggle = !credentialsExpanded)}
                      >
                        {#if credentialsExpanded}
                          <ChevronDown size={14} />
                          <span>收起凭据</span>
                        {:else}
                          <ChevronRight size={14} />
                          <span>修改凭据</span>
                        {/if}
                      </button>
                    </div>

                    {#if credentialsExpanded}
                      <div class="cred-disclosure-body">
                        <DriveProviderFields
                          bind:draft={driveDrafts[editingIndex]}
                          {fieldErrors}
                          disabled={disabled || deleting || reorderingDrives}
                          idPrefix={`drive-${editingId}`}
                          isCreate={false}
                          section="credentials"
                        />
                      </div>
                    {/if}
                  </div>
                </div>

                <div class="s-surface-footer">
                  <div class="s-footer-right">
                    {#if dirty}
                      <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        disabled={disabled || saving}
                        onclick={() => onResetDrive(editingId)}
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
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .drive-modal.is-edit {
    width: min(940px, calc(100vw - 32px));
    max-height: min(92vh, 900px);
  }

  .drive-modal.is-create {
    width: min(640px, calc(100vw - 32px));
    max-height: min(92vh, 840px);
  }

  .drive-modal-header {
    padding: 16px 22px;
    align-items: center;
  }

  .drive-modal-title-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .drive-modal-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .drive-modal-title-row .modal-title {
    margin: 0;
    font-size: 16px;
    line-height: 1.3;
  }

  .drive-modal-sub {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .drive-rank {
    display: inline-flex;
    align-items: center;
    padding: 2px 7px;
    border-radius: 5px;
    background: var(--color-bb-mark-soft);
    border: 1px solid var(--color-bb-mark-border);
    color: var(--color-bb-mark-text);
    font-size: 11.5px;
    font-weight: 700;
  }

  .discard-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 22px;
    background: var(--color-bb-run-soft);
    border-bottom: 1px solid var(--color-bb-run-border);
    color: var(--color-bb-run-text);
    font-size: 12.5px;
  }

  .discard-copy {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-weight: 500;
  }

  .discard-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .drive-modal-body {
    padding: 20px 22px;
  }

  .drive-modal-split {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.08fr);
    gap: 16px;
    align-items: start;
  }

  .compartment-form {
    min-width: 0;
  }

  .compartment-banner {
    margin-bottom: 0;
  }

  .cred-disclosure {
    border: 1px solid var(--color-bb-line);
    border-radius: 8px;
    background: var(--color-bb-surface-subtle);
    overflow: hidden;
  }

  .cred-disclosure-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 10px 12px;
  }

  .cred-disclosure-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
    flex: 1;
  }

  .cred-disclosure-meta :global(.cred-icon) {
    color: var(--color-bb-muted);
    flex-shrink: 0;
  }

  .cred-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .cred-summary-chips {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .cred-chip {
    font-size: 11px;
    padding: 2px 7px;
    border-radius: 4px;
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
  }

  .cred-disclosure-body {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 12px 14px 14px;
    border-top: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
  }

  @media (max-width: 860px) {
    .drive-modal.is-edit,
    .drive-modal.is-create {
      width: calc(100vw - 20px);
      max-height: 92vh;
    }

    .drive-modal-split {
      grid-template-columns: 1fr;
    }

    .drive-modal-body {
      padding: 16px;
    }
  }
</style>
