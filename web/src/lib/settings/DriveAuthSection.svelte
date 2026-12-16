<script lang="ts">
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import QrCode from '@lucide/svelte/icons/qr-code';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type { DriveAuthStatus, DriveProviderKind } from '../api';
  import {
    driveAuthActionLabel,
    formatDriveTimestamp,
    type DriveAuthSlot,
    type DriveAuthStatusMeta,
  } from '../settingsState';
  import Skeleton from '../Skeleton.svelte';
  import DriveQrAuthPanel from './DriveQrAuthPanel.svelte';

  interface Props {
    driveId: string;
    driveLabel: string;
    provider: DriveProviderKind;
    dirty: boolean;
    controlsDisabled: boolean;
    authSlot?: DriveAuthSlot;
    authMeta: DriveAuthStatusMeta | null;
    onAuthAction: (action: 'test' | 'reauthorize' | 'clear') => void;
    onQrStatus?: (status: DriveAuthStatus | null, confirmed: boolean) => void | Promise<void>;
  }

  let {
    driveId,
    driveLabel,
    provider,
    dirty,
    controlsDisabled,
    authSlot,
    authMeta,
    onAuthAction,
    onQrStatus,
  }: Props = $props();

  let confirmingClear = $state(false);
  let qrLoading = $state(false);
  let qrOpen = $state(false);
  let qrPanel = $state<DriveQrAuthPanel | undefined>(undefined);

  const busyAction = $derived(authSlot?.busyAction ?? null);
  const authLoading = $derived(authSlot?.loading ?? false);
  const driveAuth = $derived(authSlot?.status ?? null);
  const driveAuthError = $derived(authSlot?.error ?? '');
  const authUnsupported = $derived(authSlot?.unsupported ?? false);

  const authActionDisabled = $derived(controlsDisabled || busyAction !== null || authLoading || dirty);
  const clearActionDisabled = $derived(controlsDisabled || busyAction !== null || authLoading);
  const highlightTest = $derived(
    Boolean(
      driveAuth?.credentials_configured &&
        (driveAuth.status === 'unauthorized' || driveAuth.status === 'expired') &&
        !dirty,
    ),
  );

  $effect(() => {
    if (busyAction !== null || controlsDisabled) {
      confirmingClear = false;
    }
  });
</script>

<article class="compartment" aria-label={`${driveLabel} 授权状态`}>
  <div class="compartment-head-stack">
    <div class="compartment-title-row">
      <h5 class="compartment-title">访问授权</h5>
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
    </div>
    <p class="compartment-sub">管理该网盘的会话令牌、续期状态与连通性验证（令牌永不回显）。</p>
  </div>

  {#if authLoading && !driveAuth && !authUnsupported}
    <div class="s-skeleton-stack">
      <Skeleton width="100%" height="3rem" />
      <Skeleton width="100%" height="2.25rem" />
    </div>
  {:else if authUnsupported}
    <!-- Interim ADR-0006 (#222): quark DriveAuthSession probes land in #222; keep notice honest until then. -->
    <div class="auth-guidance">
      当前网盘类型尚未接入在线授权与目录适配；凭据已保存至配置，待对应网盘服务适配完成后可在此验证授权状态。
    </div>
  {:else}
    {#if driveAuthError && !driveAuth?.last_check?.error}
      <div class="banner banner-error compartment-banner" role="alert">{driveAuthError}</div>
    {/if}

    {#if driveAuth}
      <dl class="telemetry-grid" class:is-four={provider === 'pan115'}>
        <div class="telemetry-cell">
          <dt>令牌过期时间</dt>
          <dd class="mono tabular-nums">{formatDriveTimestamp(driveAuth.expires_at)}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>Refresh Token</dt>
          <dd>{driveAuth.has_refresh_token ? '已持有' : '未持有'}</dd>
        </div>
        {#if provider === 'pan115'}
          <div class="telemetry-cell">
            <dt>Cookie 状态</dt>
            <dd>{driveAuth.has_cookie ? '已就绪' : '未配置'}</dd>
          </div>
        {/if}
        <div class="telemetry-cell">
          <dt>账号凭据</dt>
          <dd>{driveAuth.credentials_configured ? '已配置' : '未配置'}</dd>
        </div>
      </dl>

      {#if driveAuth.last_check}
        <div
          class="auth-check-box"
          class:is-ok={driveAuth.last_check.ok}
          class:is-fail={!driveAuth.last_check.ok}
        >
          <div class="auth-check-header">
            <strong>
              最近{driveAuthActionLabel(driveAuth.last_check.action)}：{driveAuth.last_check.ok
                ? '成功'
                : '失败'}
            </strong>
            <span class="mono tabular-nums">
              {formatDriveTimestamp(driveAuth.last_check.checked_at)}
            </span>
          </div>
          <p class="auth-check-msg">{driveAuth.last_check.message}</p>
          {#if driveAuth.last_check.error}
            <p class="auth-check-err">{driveAuth.last_check.error}</p>
          {/if}
        </div>
      {:else if driveAuth.credentials_configured && driveAuth.status === 'unauthorized'}
        <div class="auth-guidance is-warn">
          凭据已保存，但尚未获取访问令牌。点击下方「测试连接」或「重新授权」完成授权。
        </div>
      {:else if !driveAuth.credentials_configured}
        <div class="auth-guidance">
          {#if provider === 'pan115'}
            尚未完成 115 授权。点击下方「扫码授权」一键登录，或在下方表单手动填写 Cookie 与 Refresh Token。
          {:else}
            请先在下方填写并保存网盘凭据，再执行连接测试或授权。
          {/if}
        </div>
      {/if}
    {/if}

    <div class="auth-actions-row">
      <div class="auth-actions-primary">
        {#if provider === 'pan115'}
          <button
            type="button"
            class={!driveAuth?.credentials_configured && !dirty ? 'btn btn-primary btn-sm' : 'btn btn-ghost btn-sm'}
            disabled={authActionDisabled || qrLoading}
            onclick={() => void qrPanel?.startQrSession()}
          >
            <QrCode size={14} />
            <span>{qrLoading ? '获取中...' : '扫码授权'}</span>
          </button>
        {/if}
        <button
          type="button"
          class={highlightTest ? 'btn btn-primary btn-sm' : 'btn btn-ghost btn-sm'}
          disabled={authActionDisabled}
          onclick={() => onAuthAction('test')}
        >
          <CheckCircle2 size={14} />
          <span>{busyAction === 'test' ? '测试中...' : '测试连接'}</span>
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={authActionDisabled}
          onclick={() => onAuthAction('reauthorize')}
        >
          <RefreshCw size={14} />
          <span>{busyAction === 'reauthorize' ? '授权中...' : '重新授权'}</span>
        </button>
      </div>

      <div class="auth-actions-danger">
        {#if confirmingClear}
          <button
            type="button"
            class="btn btn-danger btn-sm"
            disabled={clearActionDisabled}
            onclick={() => {
              confirmingClear = false;
              onAuthAction('clear');
            }}
          >
            <Trash2 size={14} />
            <span>{busyAction === 'clear' ? '清除中...' : '确认清除'}</span>
          </button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={clearActionDisabled}
            onclick={() => (confirmingClear = false)}
          >
            取消
          </button>
        {:else}
          <button
            type="button"
            class="btn btn-danger-ghost btn-sm"
            disabled={clearActionDisabled}
            onclick={() => (confirmingClear = true)}
          >
            <Trash2 size={14} />
            <span>{busyAction === 'clear' ? '清除中...' : '清除令牌缓存'}</span>
          </button>
        {/if}
      </div>
    </div>

    {#if dirty}
      <p class="s-dirty-lock-hint">凭据有未保存更改，请先保存后再测试或重新授权</p>
    {/if}

    {#if provider === 'pan115'}
      <DriveQrAuthPanel
        bind:this={qrPanel}
        {driveId}
        {driveLabel}
        disabled={authActionDisabled}
        bind:loading={qrLoading}
        bind:open={qrOpen}
        {onQrStatus}
      />
    {/if}
  {/if}
</article>

<style>
  .compartment {
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .compartment-head-stack {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .compartment-title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .compartment-title {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
    color: #f8fafc;
  }

  .compartment-sub {
    margin: 3px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .compartment-banner {
    margin-bottom: 0;
  }

  .telemetry-grid {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .telemetry-grid.is-four {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }

  .telemetry-cell {
    padding: 10px 12px;
    border: 1px solid var(--color-bb-line);
    border-radius: 7px;
    background: rgba(10, 14, 20, 0.72);
    min-width: 0;
  }

  .telemetry-cell dt {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--color-bb-muted);
    margin-bottom: 4px;
  }

  .telemetry-cell dd {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: #f8fafc;
    overflow-wrap: anywhere;
  }

  .auth-check-box {
    padding: 11px 13px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line);
    background: rgba(10, 14, 20, 0.72);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .auth-check-box.is-ok {
    border-color: rgba(16, 185, 129, 0.3);
    background: rgba(16, 185, 129, 0.06);
  }

  .auth-check-box.is-fail {
    border-color: rgba(244, 63, 94, 0.36);
    background: rgba(244, 63, 94, 0.07);
  }

  .auth-check-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12.5px;
    color: #f8fafc;
  }

  .auth-check-header span {
    font-size: 11.5px;
    color: var(--color-bb-muted);
  }

  .auth-check-msg {
    margin: 0;
    font-size: 12.5px;
    color: var(--color-bb-ink);
  }

  .auth-check-err {
    margin: 0;
    font-size: 12px;
    color: #fda4af;
    overflow-wrap: anywhere;
  }

  .auth-guidance {
    padding: 10px 12px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line);
    background: rgba(255, 255, 255, 0.025);
    font-size: 12px;
    line-height: 1.55;
    color: var(--color-bb-muted);
  }

  .auth-guidance.is-warn {
    border-color: rgba(245, 158, 11, 0.28);
    background: rgba(245, 158, 11, 0.07);
    color: #fde68a;
  }

  .auth-actions-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 12px;
  }

  .auth-actions-primary,
  .auth-actions-danger {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  @media (max-width: 900px) {
    .telemetry-grid.is-four {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  @media (max-width: 640px) {
    .compartment {
      padding: 14px 16px;
    }

    .telemetry-grid,
    .telemetry-grid.is-four {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
