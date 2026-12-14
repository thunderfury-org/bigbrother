<script lang="ts">
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type { Pan123AuthStatus } from './api';
  import {
    driveAuthActionLabel,
    driveAuthStatusMeta,
    formatDriveTimestamp,
  } from './settingsState';
  import Skeleton from './Skeleton.svelte';

  let {
    driveAuth,
    loading,
    error,
    busyAction,
    onAction,
  }: {
    driveAuth: Pan123AuthStatus | null;
    loading: boolean;
    error: string;
    busyAction: 'test' | 'reauthorize' | 'clear' | null;
    onAction: (action: 'test' | 'reauthorize' | 'clear') => void;
  } = $props();
</script>

<article class="panel settings-card" aria-label="123 云盘授权状态">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">123 云盘授权状态（Drive Authorization）</h2>
      <p class="card-desc">
        展示当前 Library Drive 授权与缓存状态，并支持手动测试连接、强制重新授权与清除令牌缓存（不返回明文令牌）。
      </p>
    </div>
    {#if driveAuth}
      {@const meta = driveAuthStatusMeta(driveAuth.status)}
      <span
        class="section-pill"
        class:is-live={meta.tone === 'ok'}
        class:is-warn={meta.tone === 'warn'}
        class:is-danger={meta.tone === 'danger'}
        class:is-readonly={meta.tone === 'muted'}
      >
        {meta.label}
      </span>
    {/if}
  </div>

  {#if error && !driveAuth?.last_check?.error}
    <div class="banner banner-error" role="alert">{error}</div>
  {/if}

  {#if loading && !driveAuth}
    <div class="skeleton-stack">
      <Skeleton width="100%" height="2.25rem" />
      <Skeleton width="100%" height="2.25rem" />
    </div>
  {:else if driveAuth}
    <dl class="readonly-grid">
      <div class="readonly-item">
        <dt>Drive Credential</dt>
        <dd>{driveAuth.credentials_configured ? '已配置' : '未配置'}</dd>
      </div>
      <div class="readonly-item">
        <dt>授权状态</dt>
        <dd>{driveAuthStatusMeta(driveAuth.status).label}</dd>
      </div>
      <div class="readonly-item">
        <dt>令牌过期时间</dt>
        <dd class="mono">{formatDriveTimestamp(driveAuth.expires_at)}</dd>
      </div>
      <div class="readonly-item">
        <dt>Refresh Token</dt>
        <dd>{driveAuth.has_refresh_token ? '已持有' : '未持有'}</dd>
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
          <span class="mono">{formatDriveTimestamp(driveAuth.last_check.checked_at)}</span>
        </div>
        <p class="auth-check-msg">{driveAuth.last_check.message}</p>
        {#if driveAuth.last_check.error}
          <p class="auth-check-err">{driveAuth.last_check.error}</p>
        {/if}
      </div>
    {:else}
      <div class="readonly-note">
        尚未执行过连接测试或重新授权。保存凭据后点击下方「测试连接」或「重新授权」即可验证访问状态。
      </div>
    {/if}
  {/if}

  <div class="card-actions auth-actions">
    <button
      type="button"
      class="btn btn-primary btn-sm"
      disabled={busyAction !== null || loading}
      onclick={() => onAction('test')}
    >
      <CheckCircle2 size={14} />
      <span>{busyAction === 'test' ? '测试中...' : '测试连接'}</span>
    </button>
    <button
      type="button"
      class="btn btn-ghost btn-sm"
      disabled={busyAction !== null || loading}
      onclick={() => onAction('reauthorize')}
    >
      <RefreshCw size={14} />
      <span>{busyAction === 'reauthorize' ? '授权中...' : '重新授权'}</span>
    </button>
    <button
      type="button"
      class="btn btn-danger-ghost btn-sm"
      disabled={busyAction !== null || loading}
      onclick={() => onAction('clear')}
    >
      <Trash2 size={14} />
      <span>{busyAction === 'clear' ? '清除中...' : '清除令牌缓存'}</span>
    </button>
  </div>
</article>

<style>
  .settings-card {
    margin-bottom: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .settings-card .panel-header {
    align-items: flex-start;
    margin-bottom: 0;
  }

  .card-desc {
    margin: 4px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .section-pill {
    flex-shrink: 0;
    font-size: 11px;
    font-weight: 600;
    font-family: var(--font-mono);
    padding: 3px 8px;
    border-radius: 5px;
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
    background: rgba(255, 255, 255, 0.04);
  }

  .section-pill.is-live {
    color: #34d399;
    background: rgba(16, 185, 129, 0.12);
    border-color: rgba(16, 185, 129, 0.28);
  }

  .section-pill.is-warn {
    color: #fbbf24;
    background: rgba(245, 158, 11, 0.12);
    border-color: rgba(245, 158, 11, 0.28);
  }

  .section-pill.is-danger {
    color: #fb7185;
    background: rgba(244, 63, 94, 0.12);
    border-color: rgba(244, 63, 94, 0.28);
  }

  .section-pill.is-readonly {
    color: #cbd5e1;
    background: rgba(148, 163, 184, 0.14);
    border-color: rgba(148, 163, 184, 0.3);
  }

  .card-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--color-bb-line);
  }

  .auth-actions {
    flex-wrap: wrap;
  }

  .auth-check-box {
    padding: 10px 12px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-line);
    background: rgba(10, 14, 20, 0.7);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .auth-check-box.is-ok {
    border-color: rgba(16, 185, 129, 0.32);
    background: rgba(16, 185, 129, 0.08);
  }

  .auth-check-box.is-fail {
    border-color: rgba(244, 63, 94, 0.38);
    background: rgba(244, 63, 94, 0.08);
  }

  .auth-check-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12px;
    color: #ffffff;
  }

  .auth-check-header span {
    font-size: 11px;
    color: var(--color-bb-muted);
  }

  .auth-check-msg {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-ink);
  }

  .auth-check-err {
    margin: 0;
    font-size: 12px;
    color: #fda4af;
    overflow-wrap: anywhere;
  }

  .readonly-grid {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    gap: 12px;
  }

  .readonly-item {
    padding: 10px 12px;
    border: 1px solid var(--color-bb-line);
    border-radius: 6px;
    background: rgba(10, 14, 20, 0.7);
  }

  .readonly-item dt {
    font-size: 11px;
    font-weight: 600;
    color: var(--color-bb-muted);
    margin-bottom: 4px;
  }

  .readonly-item dd {
    margin: 0;
    font-size: 13px;
    color: #ffffff;
  }

  .readonly-note {
    padding: 10px 12px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-line);
    background: rgba(255, 255, 255, 0.03);
    font-size: 12px;
    line-height: 1.55;
    color: var(--color-bb-muted);
  }

  .skeleton-stack {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 12px;
  }
</style>
