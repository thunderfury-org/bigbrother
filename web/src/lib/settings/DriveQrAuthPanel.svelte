<script lang="ts">
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import X from '@lucide/svelte/icons/x';
  import {
    pollDriveQrAuth,
    startDriveQrAuth,
    type DriveAuthStatus,
    type DriveProviderKind,
    type DriveQrAuthMode,
  } from '../api';
  import { parseDriveAuthApiError } from '../settingsState';

  interface Props {
    driveId: string;
    driveLabel: string;
    provider?: DriveProviderKind;
    disabled: boolean;
    loading?: boolean;
    open?: boolean;
    onQrStatus?: (status: DriveAuthStatus | null, confirmed: boolean) => void | Promise<void>;
  }

  let {
    driveId,
    driveLabel,
    provider = 'pan115',
    disabled,
    loading = $bindable(false),
    open = $bindable(false),
    onQrStatus,
  }: Props = $props();

  let qrOpenApiOnly = $state(false);
  let qrMode = $state<DriveQrAuthMode>('hybrid');
  let qrSvg = $state('');
  let qrImage = $state('');
  let qrPhase = $state<
    'idle' | 'waiting' | 'scanned' | 'fallback' | 'confirmed' | 'expired' | 'canceled' | 'error'
  >('idle');
  let qrNotice = $state('');
  let qrError = $state('');
  let pollTimer: ReturnType<typeof setTimeout> | null = null;
  let pollGeneration = 0;

  const isQuark = $derived(provider === 'quark');
  const appName = $derived(isQuark ? '夸克 App' : '115 App');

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

  export function closeQrPanel() {
    stopQrPolling();
    open = false;
    loading = false;
  }

  function scheduleQrPoll(gen: number, targetDriveId: string, sessionId: string) {
    pollTimer = setTimeout(() => {
      void runQrPoll(gen, targetDriveId, sessionId);
    }, 1500);
  }

  async function runQrPoll(gen: number, targetDriveId: string, sessionId: string) {
    if (gen !== pollGeneration || !open) return;
    try {
      const res = await pollDriveQrAuth(targetDriveId, sessionId);
      if (gen !== pollGeneration || !open) return;
      switch (res.status) {
        case 'waiting':
          if (qrPhase !== 'fallback') {
            qrPhase = 'waiting';
          }
          scheduleQrPoll(gen, targetDriveId, sessionId);
          break;
        case 'scanned':
          qrPhase = 'scanned';
          qrNotice = `手机已扫码，请在 ${appName} 内确认登录…`;
          qrError = '';
          scheduleQrPoll(gen, targetDriveId, sessionId);
          break;
        case 'fallback_pkce':
          qrPhase = 'fallback';
          qrMode = 'openapi_only';
          qrSvg = res.qrcode_svg;
          qrImage = '';
          qrError = '';
          qrNotice = '已保存网页 Cookie，请使用 115 App 再扫一次二维码完成开放平台授权。';
          if (res.drive_auth) {
            void onQrStatus?.(res.drive_auth, false);
          }
          scheduleQrPoll(gen, targetDriveId, sessionId);
          break;
        case 'confirmed':
          stopQrPolling();
          qrPhase = 'confirmed';
          qrError = '';
          qrNotice = isQuark
            ? res.has_cookie
              ? '夸克 TV 扫码授权完成，原画 302 播放与网页 Cookie 均已就绪。'
              : '夸克 TV 扫码授权完成，原画 302 播放已就绪；如需转存请继续在右侧填写网页 Cookie。'
            : res.has_cookie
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
      if (gen !== pollGeneration || !open) return;
      stopQrPolling();
      qrPhase = 'error';
      qrNotice = '';
      qrError = parseDriveAuthApiError(err).message;
    }
  }

  export async function startQrSession() {
    if (disabled || loading) return;
    stopQrPolling();
    const gen = pollGeneration;
    const targetDriveId = driveId;
    open = true;
    loading = true;
    qrError = '';
    qrNotice = isQuark ? '正在向夸克获取 TV 授权二维码…' : '正在向 115 获取授权二维码…';
    try {
      const start = await startDriveQrAuth(targetDriveId, isQuark ? true : qrOpenApiOnly);
      if (gen !== pollGeneration || !open) return;
      qrMode = start.mode;
      qrSvg = start.qrcode_svg;
      qrImage = start.qrcode_image ?? '';
      qrPhase = 'waiting';
      qrNotice = isQuark
        ? '请使用夸克 App 扫描下方二维码完成 TV 授权（用于原画 302 播放）。'
        : start.mode === 'hybrid'
          ? '请使用 115 App 扫描下方二维码，将一次完成 Cookie 与开放平台授权。'
          : '请使用 115 App 扫描下方二维码完成开放平台授权。';
      scheduleQrPoll(gen, targetDriveId, start.session_id);
    } catch (err) {
      if (gen !== pollGeneration || !open) return;
      qrPhase = 'error';
      qrNotice = '';
      qrError = parseDriveAuthApiError(err).message;
    } finally {
      if (gen === pollGeneration) {
        loading = false;
      }
    }
  }
</script>

{#if open}
  <div class="qr-panel" role="region" aria-label={`${driveLabel} 扫码授权`}>
    <div class="qr-panel-head">
      <div class="qr-panel-title-row">
        <strong>{isQuark ? '夸克 TV 扫码授权' : '115 扫码授权'}</strong>
        <span class="s-pill">
          {isQuark ? 'TV 播放授权' : qrMode === 'hybrid' ? '一键全授权' : '开放平台授权'}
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

    {#if !isQuark}
      <label class="s-checkbox qr-mode-toggle">
        <input
          type="checkbox"
          bind:checked={qrOpenApiOnly}
          disabled={loading || disabled}
          onchange={() => void startQrSession()}
        />
        <span>仅获取 OpenAPI 授权（不保存 Cookie）</span>
      </label>
    {/if}

    {#if qrError}
      <div class="banner banner-error qr-banner" role="alert">{qrError}</div>
    {/if}

    <div class="qr-panel-body">
      {#if qrImage}
        <div class="qr-svg-box" aria-label="夸克 TV 授权二维码">
          <img class="qr-img" src={qrImage} alt="夸克 TV 授权二维码" />
        </div>
      {:else if qrSvg}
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
            disabled={loading || disabled}
            onclick={() => void startQrSession()}
          >
            <RefreshCw size={13} />
            <span>{loading ? '获取中...' : '刷新二维码'}</span>
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .qr-panel {
    padding: 14px 16px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-mark-border);
    background: var(--color-bb-surface-subtle);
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
    color: var(--color-bb-ink-strong);
  }

  .qr-mode-toggle {
    font-size: 12.5px;
  }

  .qr-banner {
    margin-bottom: 0;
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
    border: 1px solid var(--color-bb-line);
    background: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .qr-svg-box :global(svg),
  .qr-img {
    width: 100%;
    height: 100%;
    display: block;
    object-fit: contain;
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
    color: var(--color-bb-run-text);
  }

  .qr-notice.is-ok {
    color: var(--color-bb-ok-text);
    font-weight: 550;
  }

  .qr-panel-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
</style>
