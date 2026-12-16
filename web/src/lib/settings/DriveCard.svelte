<script lang="ts">
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import QrCode from '@lucide/svelte/icons/qr-code';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Save from '@lucide/svelte/icons/save';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import {
    pollDriveQrAuth,
    startDriveQrAuth,
    type DriveAuthStatus,
    type DriveQrAuthMode,
  } from '../api';
  import {
    driveAuthActionLabel,
    driveAuthStatusMeta,
    driveProviderLabel,
    formatDriveTimestamp,
    parseDriveAuthApiError,
    type DriveAuthSlot,
    type DriveDraft,
  } from '../settingsState';
  import Skeleton from '../Skeleton.svelte';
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

  let confirmingClear = $state(false);
  let confirmingDelete = $state(false);

  let qrOpen = $state(false);
  let qrOpenApiOnly = $state(false);
  let qrLoading = $state(false);
  let qrMode = $state<DriveQrAuthMode>('hybrid');
  let qrSvg = $state('');
  let qrPhase = $state<
    'idle' | 'waiting' | 'scanned' | 'fallback' | 'confirmed' | 'expired' | 'canceled' | 'error'
  >('idle');
  let qrNotice = $state('');
  let qrError = $state('');
  let pollTimer: ReturnType<typeof setTimeout> | null = null;
  let pollGeneration = 0;

  function stopQrPolling() {
    pollGeneration += 1;
    if (pollTimer !== null) {
      clearTimeout(pollTimer);
      pollTimer = null;
    }
  }

  $effect(() => {
    return () => {
      stopQrPolling();
    };
  });

  function closeQrPanel() {
    stopQrPolling();
    qrOpen = false;
    qrLoading = false;
  }

  function scheduleQrPoll(gen: number, driveId: string, sessionId: string) {
    pollTimer = setTimeout(() => {
      void runQrPoll(gen, driveId, sessionId);
    }, 1500);
  }

  async function runQrPoll(gen: number, driveId: string, sessionId: string) {
    if (gen !== pollGeneration || !qrOpen) return;
    try {
      const res = await pollDriveQrAuth(driveId, sessionId);
      if (gen !== pollGeneration || !qrOpen) return;
      switch (res.status) {
        case 'waiting':
          if (qrPhase !== 'fallback') {
            qrPhase = 'waiting';
          }
          scheduleQrPoll(gen, driveId, sessionId);
          break;
        case 'scanned':
          qrPhase = 'scanned';
          qrNotice = '手机已扫码，请在 115 App 内确认登录…';
          qrError = '';
          scheduleQrPoll(gen, driveId, sessionId);
          break;
        case 'fallback_pkce':
          qrPhase = 'fallback';
          qrMode = 'openapi_only';
          qrSvg = res.qrcode_svg;
          qrError = '';
          qrNotice = '已保存网页 Cookie，请使用 115 App 再扫一次二维码完成开放平台授权。';
          if (res.drive_auth) {
            void onQrStatus?.(res.drive_auth, false);
          }
          scheduleQrPoll(gen, driveId, sessionId);
          break;
        case 'confirmed':
          stopQrPolling();
          qrPhase = 'confirmed';
          qrError = '';
          qrNotice = res.has_cookie
            ? '扫码授权完成，网页 Cookie 与开放平台令牌已就绪。'
            : '扫码授权完成，开放平台令牌已就绪。';
          await onQrStatus?.(res.drive_auth ?? null, true);
          break;
        case 'expired':
          stopQrPolling();
          qrPhase = 'expired';
          qrNotice = '';
          qrError = '二维码已过期，请点击「刷新二维码」重新生成。';
          break;
        case 'canceled':
          stopQrPolling();
          qrPhase = 'canceled';
          qrNotice = '手机端已取消本次扫码授权。';
          qrError = '';
          break;
      }
    } catch (err) {
      if (gen !== pollGeneration || !qrOpen) return;
      stopQrPolling();
      qrPhase = 'error';
      qrNotice = '';
      qrError = parseDriveAuthApiError(err).message;
    }
  }

  async function startQrSession() {
    if (authActionDisabled || qrLoading) return;
    stopQrPolling();
    const gen = pollGeneration;
    const driveId = draft.drive_id;
    qrOpen = true;
    qrLoading = true;
    qrError = '';
    qrNotice = '正在向 115 获取授权二维码…';
    try {
      const start = await startDriveQrAuth(driveId, qrOpenApiOnly);
      if (gen !== pollGeneration || !qrOpen) return;
      qrMode = start.mode;
      qrSvg = start.qrcode_svg;
      qrPhase = 'waiting';
      qrNotice =
        start.mode === 'hybrid'
          ? '请使用 115 App 扫描下方二维码，将一次完成 Cookie 与开放平台授权。'
          : '请使用 115 App 扫描下方二维码完成开放平台授权。';
      scheduleQrPoll(gen, driveId, start.session_id);
    } catch (err) {
      if (gen !== pollGeneration || !qrOpen) return;
      qrPhase = 'error';
      qrNotice = '';
      qrError = parseDriveAuthApiError(err).message;
    } finally {
      if (gen === pollGeneration) {
        qrLoading = false;
      }
    }
  }

  const busyAction = $derived(authSlot?.busyAction ?? null);
  const authLoading = $derived(authSlot?.loading ?? false);
  const driveAuth = $derived(authSlot?.status ?? null);
  const driveAuthError = $derived(authSlot?.error ?? '');
  const authUnsupported = $derived(authSlot?.unsupported ?? false);

  $effect(() => {
    if (busyAction !== null || disabled) {
      confirmingClear = false;
    }
    if (deleting || disabled || saving) {
      confirmingDelete = false;
    }
  });

  const driveLabel = $derived(draft.name.trim() || draft.drive_id);
  const authMeta = $derived(driveAuth ? driveAuthStatusMeta(driveAuth.status) : null);
  const controlsDisabled = $derived(disabled || saving || deleting || reordering);
  const reorderLocked = $derived(controlsDisabled || anyDriveDirty);
  const authActionDisabled = $derived(controlsDisabled || busyAction !== null || authLoading || dirty);
  const clearActionDisabled = $derived(controlsDisabled || busyAction !== null || authLoading);
  const highlightTest = $derived(
    Boolean(
      driveAuth?.credentials_configured &&
        (driveAuth.status === 'unauthorized' || driveAuth.status === 'expired') &&
        !dirty,
    ),
  );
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
      <!-- Interim ADR-0006 (#221/#222): pan115/quark DriveAuthSession probes land in follow-up adapters; keep notice honest until then. -->
      <div class="auth-guidance">
        当前网盘类型尚未接入在线授权探测；凭据已保存至配置，待对应网盘服务适配接入后可在此验证授权状态。
      </div>
    {:else}
      {#if driveAuthError && !driveAuth?.last_check?.error}
        <div class="banner banner-error compartment-banner" role="alert">{driveAuthError}</div>
      {/if}

      {#if driveAuth}
        <dl class="telemetry-grid" class:is-four={draft.provider === 'pan115'}>
          <div class="telemetry-cell">
            <dt>令牌过期时间</dt>
            <dd class="mono tabular-nums">{formatDriveTimestamp(driveAuth.expires_at)}</dd>
          </div>
          <div class="telemetry-cell">
            <dt>Refresh Token</dt>
            <dd>{driveAuth.has_refresh_token ? '已持有' : '未持有'}</dd>
          </div>
          {#if draft.provider === 'pan115'}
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
            {#if draft.provider === 'pan115'}
              尚未完成 115 授权。点击下方「扫码授权」一键登录，或在下方表单手动填写 Cookie 与 Refresh Token。
            {:else}
              请先在下方填写并保存网盘凭据，再执行连接测试或授权。
            {/if}
          </div>
        {/if}
      {/if}

      <div class="auth-actions-row">
        <div class="auth-actions-primary">
          {#if draft.provider === 'pan115'}
            <button
              type="button"
              class={!driveAuth?.credentials_configured && !dirty ? 'btn btn-primary btn-sm' : 'btn btn-ghost btn-sm'}
              disabled={authActionDisabled || qrLoading}
              onclick={() => void startQrSession()}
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

      {#if draft.provider === 'pan115' && qrOpen}
        <div class="qr-panel" role="region" aria-label={`${driveLabel} 扫码授权`}>
          <div class="qr-panel-head">
            <div class="qr-panel-title-row">
              <strong>115 扫码授权</strong>
              <span class="s-pill">
                {qrMode === 'hybrid' ? '一键全授权' : '开放平台授权'}
              </span>
            </div>
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              aria-label="关闭扫码面板"
              onclick={closeQrPanel}
            >
              <X size={13} />
              <span>关闭</span>
            </button>
          </div>

          <label class="s-checkbox qr-mode-toggle">
            <input
              type="checkbox"
              bind:checked={qrOpenApiOnly}
              disabled={qrLoading || authActionDisabled}
              onchange={() => void startQrSession()}
            />
            <span>仅获取 OpenAPI 授权（不保存 Cookie）</span>
          </label>

          {#if qrError}
            <div class="banner banner-error compartment-banner" role="alert">{qrError}</div>
          {/if}

          <div class="qr-panel-body">
            {#if qrSvg}
              <div class="qr-svg-box" aria-label="115 授权二维码">
                {@html qrSvg}
              </div>
            {/if}

            <div class="qr-meta">
              {#if qrNotice}
                <p
                  class="qr-notice"
                  class:is-ok={qrPhase === 'confirmed'}
                  class:is-warn={qrPhase === 'fallback' || qrPhase === 'scanned'}
                >
                  {qrNotice}
                </p>
              {/if}

              <div class="qr-panel-actions">
                <button
                  type="button"
                  class="btn btn-ghost btn-sm"
                  disabled={qrLoading || authActionDisabled}
                  onclick={() => void startQrSession()}
                >
                  <RefreshCw size={13} />
                  <span>{qrLoading ? '获取中...' : '刷新二维码'}</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      {/if}
    {/if}
  </article>

  <form
    class="compartment compartment-form"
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

  .compartment {
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .compartment-form {
    padding: 0;
    gap: 0;
    border-top: 1px solid var(--color-bb-line);
  }

  .compartment-body {
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 16px;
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

  .compartment-sub {
    margin: 3px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .compartment-note {
    font-size: 12px;
    color: var(--color-bb-subtle);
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

  .qr-panel {
    padding: 14px 16px;
    border-radius: 8px;
    border: 1px solid rgba(16, 185, 129, 0.28);
    background: rgba(10, 14, 20, 0.85);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .qr-panel-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .qr-panel-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: #f8fafc;
  }

  .qr-mode-toggle {
    font-size: 12.5px;
  }

  .qr-panel-body {
    display: flex;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }

  .qr-svg-box {
    width: 152px;
    height: 152px;
    padding: 8px;
    border-radius: 8px;
    background: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .qr-svg-box :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }

  .qr-meta {
    flex: 1;
    min-width: 180px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .qr-notice {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.55;
    color: var(--color-bb-muted);
  }

  .qr-notice.is-warn {
    color: #fde68a;
  }

  .qr-notice.is-ok {
    color: #34d399;
    font-weight: 550;
  }

  .qr-panel-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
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
    .drive-card-header,
    .compartment,
    .compartment-body {
      padding: 14px 16px;
    }

    .telemetry-grid,
    .telemetry-grid.is-four {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
