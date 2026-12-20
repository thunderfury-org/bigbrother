<script lang="ts">
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import {
    driveAuthStatusMeta,
    driveProviderLabel,
    formatDriveTimestamp,
    type DriveAuthSlot,
    type DriveDraft,
  } from '../settingsState';
  import ConfirmDialog from '../ui/ConfirmDialog.svelte';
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
    authSlot?: DriveAuthSlot;
    onEdit: () => void;
    onMove: (direction: 'up' | 'down') => void;
    onDelete: () => void;
  }

  let {
    draft,
    index,
    total,
    dirty,
    anyDriveDirty,
    saving,
    deleting,
    reordering,
    disabled = false,
    authSlot,
    onEdit,
    onMove,
    onDelete,
  }: Props = $props();

  let confirmingDelete = $state(false);

  $effect(() => {
    if (deleting || disabled || saving) {
      confirmingDelete = false;
    }
  });

  const driveLabel = $derived(draft.name.trim() || draft.drive_id);
  const driveAuth = $derived(authSlot?.status ?? null);
  const controlsDisabled = $derived(disabled || saving || deleting || reordering);
  const reorderLocked = $derived(controlsDisabled || anyDriveDirty);

  const authSummary = $derived.by(() => {
    if (authSlot?.unsupported) {
      return {
        label: '待接入',
        tone: 'muted' as const,
        note: '暂不支持在线授权',
      };
    }
    if (authSlot?.loading && !driveAuth) {
      return {
        label: '检查中',
        tone: 'muted' as const,
        note: '正在读取授权状态',
      };
    }
    if (!driveAuth) {
      return {
        label: '未知',
        tone: 'muted' as const,
        note: authSlot?.error || '打开弹框查看授权详情',
      };
    }
    const meta = driveAuthStatusMeta(driveAuth.status);
    let note = '尚未配置授权凭据';
    if (driveAuth.status === 'authorized') {
      note = driveAuth.expires_at
        ? `有效期至 ${formatDriveTimestamp(driveAuth.expires_at)}`
        : '访问会话已就绪';
    } else if (driveAuth.status === 'expired') {
      note = '访问令牌已过期，请续期或重新授权';
    } else if (driveAuth.status === 'unauthorized') {
      note = driveAuth.credentials_configured
        ? '凭据已保存，待测试连接或扫码授权'
        : '尚未完成授权';
    }
    return {
      label: meta.label,
      tone: meta.tone,
      note,
    };
  });

  const credentialSummary = $derived.by(() => {
    switch (draft.provider) {
      case 'pan123': {
        const userPart = draft.username.trim() ? `账号 ${draft.username.trim()}` : '未填账号';
        const passPart = draft.password.status.configured ? '密码已保存' : '密码未配置';
        return `${userPart} · ${passPart}`;
      }
      case 'pan115': {
        const rtPart = draft.refresh_token.status.configured ? 'Token 已持有' : 'Token 未配置';
        const ckPart = draft.cookie.status.configured ? 'Cookie 已保存' : 'Cookie 未配置';
        return `${rtPart} · ${ckPart}`;
      }
      case 'quark': {
        const rtPart = draft.refresh_token.status.configured ? 'TV Token 已配置' : 'TV Token 待扫码';
        const ckPart = draft.cookie.status.configured ? 'Cookie 已保存' : 'Cookie 未配置';
        return `${rtPart} · ${ckPart}`;
      }
    }
  });

  const needsAuthAttention = $derived(
    !authSlot?.unsupported &&
      (driveAuth?.status === 'expired' ||
        driveAuth?.status === 'unauthorized' ||
        driveAuth?.status === 'unconfigured'),
  );

  const inlineNotice = $derived.by(() => {
    if (driveAuth?.last_check && !driveAuth.last_check.ok) {
      return {
        tone: 'danger' as const,
        text: driveAuth.last_check.error || driveAuth.last_check.message,
      };
    }
    if (authSlot?.error) {
      return {
        tone: 'danger' as const,
        text: authSlot.error,
      };
    }
    return null;
  });
</script>

<article
  class="s-surface drive-card"
  class:is-highlighted={dirty}
  class:is-disabled={!draft.enabled}
  data-testid={`drive-card-${draft.drive_id}`}
  aria-label={driveLabel}
>
  <header class="drive-card-head">
    <div class="drive-card-title-block">
      <div class="drive-card-top-row">
        <span class="drive-rank mono tabular-nums">#{index + 1}</span>
        <span class="drive-prio mono tabular-nums">P{draft.priority}</span>
        <h4 class="drive-card-name" title={driveLabel}>{driveLabel}</h4>
      </div>
      <div class="drive-card-meta-row">
        <code class="drive-id mono">{draft.drive_id}</code>
        <span class="s-pill">{driveProviderLabel(draft.provider)}</span>
        <span class="s-pill" class:is-live={draft.enabled} class:is-readonly={!draft.enabled}>
          {draft.enabled ? '已启用' : '已停用'}
        </span>
        {#if dirty}
          <span class="s-pill is-dirty">未保存</span>
        {/if}
      </div>
    </div>

    <span
      class="s-pill auth-status-pill"
      class:is-live={authSummary.tone === 'ok'}
      class:is-warn={authSummary.tone === 'warn'}
      class:is-danger={authSummary.tone === 'danger'}
      class:is-readonly={authSummary.tone === 'muted'}
    >
      <span class="s-pill-dot" aria-hidden="true"></span>
      <span>{authSummary.label}</span>
    </span>
  </header>

  <div class="drive-card-body">
    <div class="info-list">
      <div class="info-row">
        <span class="info-label">
          <FolderOpen size={13} aria-hidden="true" />
          <span>远端目录</span>
        </span>
        <code class="info-value mono" title={draft.remote_path || '/'}>{draft.remote_path || '/'}</code>
      </div>

      <div class="info-row">
        <span class="info-label">
          <ShieldCheck size={13} aria-hidden="true" />
          <span>授权状态</span>
        </span>
        <span class="info-value" title={authSummary.note}>{authSummary.note}</span>
      </div>

      <div class="info-row">
        <span class="info-label">
          <KeyRound size={13} aria-hidden="true" />
          <span>凭据配置</span>
        </span>
        <span class="info-value" title={credentialSummary}>{credentialSummary}</span>
      </div>
    </div>

    {#if inlineNotice}
      <p class="card-error-line" title={inlineNotice.text}>{inlineNotice.text}</p>
    {/if}
  </div>

  <footer class="drive-card-footer">
    <div class="card-footer-left">
      {#if total >= 2}
        <button
          type="button"
          class="btn btn-ghost btn-sm icon-btn"
          disabled={reorderLocked || index === 0}
          title={anyDriveDirty ? '请先保存或放弃未保存更改后再调整顺序' : '上移优先级'}
          aria-label={`上移 ${driveLabel}`}
          onclick={() => onMove('up')}
        >
          <ArrowUp size={13} />
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-sm icon-btn"
          disabled={reorderLocked || index >= total - 1}
          title={anyDriveDirty ? '请先保存或放弃未保存更改后再调整顺序' : '下移优先级'}
          aria-label={`下移 ${driveLabel}`}
          onclick={() => onMove('down')}
        >
          <ArrowDown size={13} />
        </button>
      {/if}

      <button
        type="button"
        class="btn btn-danger-ghost btn-sm icon-btn"
        disabled={controlsDisabled}
        title={`删除 ${driveLabel}`}
        aria-label={`删除 ${driveLabel}`}
        onclick={() => (confirmingDelete = true)}
      >
        <Trash2 size={13} />
      </button>
    </div>

    <button
      type="button"
      class={needsAuthAttention && draft.enabled ? 'btn btn-primary btn-sm' : 'btn btn-ghost btn-sm'}
      disabled={disabled || deleting}
      aria-label={`编辑与授权 ${driveLabel}`}
      onclick={onEdit}
    >
      <SlidersHorizontal size={13} />
      <span>{saving ? '保存中...' : '编辑与授权'}</span>
    </button>
  </footer>
</article>

<ConfirmDialog
  open={confirmingDelete}
  title="确认删除网盘"
  description={`确定要从配置中移除「${driveLabel}」(${draft.drive_id}) 吗？此操作不会删除网盘内的远程文件，但会立即停止对该网盘的同步与导入。`}
  confirmLabel={deleting ? '删除中...' : '确认删除'}
  loading={deleting}
  onConfirm={() => {
    confirmingDelete = false;
    onDelete();
  }}
  onCancel={() => {
    confirmingDelete = false;
  }}
/>

<style>
  .drive-card {
    display: flex;
    flex-direction: column;
    min-width: 0;
    transition: border-color 0.15s ease;
  }

  .drive-card:hover {
    border-color: var(--color-bb-line-strong);
  }

  .drive-card.is-disabled {
    opacity: 0.72;
  }

  .drive-card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 18px 20px 14px;
    border-bottom: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .drive-card-title-block {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-width: 0;
  }

  .drive-card-top-row {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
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
    flex-shrink: 0;
  }

  .drive-prio {
    font-size: 11.5px;
    color: var(--color-bb-subtle);
    flex-shrink: 0;
  }

  .drive-card-name {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    color: var(--color-bb-ink-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .drive-card-meta-row {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .drive-id {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
  }

  .auth-status-pill {
    flex-shrink: 0;
  }

  .drive-card-body {
    flex: 1;
    padding: 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .info-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .info-row {
    display: grid;
    grid-template-columns: 92px minmax(0, 1fr);
    align-items: center;
    gap: 10px;
    font-size: 12.5px;
  }

  .info-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--color-bb-muted);
    white-space: nowrap;
  }

  .info-value {
    color: var(--color-bb-ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card-error-line {
    margin: 2px 0 0;
    padding: 8px 10px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-danger-border);
    background: var(--color-bb-danger-soft);
    color: var(--color-bb-danger-text);
    font-size: 12px;
    line-height: 1.45;
    overflow: hidden;
    display: -webkit-box;
    line-clamp: 2;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  .drive-card-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 12px 20px;
    border-top: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .card-footer-left {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .icon-btn {
    padding-left: 8px;
    padding-right: 8px;
  }
</style>
