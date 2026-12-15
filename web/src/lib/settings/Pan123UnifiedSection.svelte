<script lang="ts">
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Save from '@lucide/svelte/icons/save';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type { Pan123AuthStatus } from '../api';
  import SecretField from '../SecretField.svelte';
  import Skeleton from '../Skeleton.svelte';
  import {
    driveAuthActionLabel,
    driveAuthStatusMeta,
    formatDriveTimestamp,
    type SectionReloadBadge,
    type SecretFieldState,
    type SettingsDrafts,
  } from '../settingsState';
  import './settings.css';

  interface Props {
    draft: SettingsDrafts['drives'];
    badge: SectionReloadBadge;
    dirty: boolean;
    saving: boolean;
    disabled?: boolean;
    sectionError: string;
    fieldErrors: Record<string, string>;
    driveAuth: Pan123AuthStatus | null;
    driveAuthLoading: boolean;
    driveAuthError: string;
    busyAction: 'test' | 'reauthorize' | 'clear' | null;
    onAuthAction: (action: 'test' | 'reauthorize' | 'clear') => void;
    onSubmit: (e: SubmitEvent) => void;
    onReset: () => void;
  }

  let {
    draft = $bindable(),
    badge,
    dirty,
    saving,
    disabled = false,
    sectionError,
    fieldErrors,
    driveAuth,
    driveAuthLoading,
    driveAuthError,
    busyAction,
    onAuthAction,
    onSubmit,
    onReset,
  }: Props = $props();

  let confirmingClear = $state(false);

  $effect(() => {
    if (busyAction !== null || disabled) {
      confirmingClear = false;
    }
  });

  const authMeta = $derived(driveAuth ? driveAuthStatusMeta(driveAuth.status) : null);
  const authActionDisabled = $derived(disabled || busyAction !== null || driveAuthLoading || dirty);
  const clearActionDisabled = $derived(disabled || busyAction !== null || driveAuthLoading);
  const highlightTest = $derived(
    Boolean(
      driveAuth?.credentials_configured &&
        (driveAuth.status === 'unauthorized' || driveAuth.status === 'expired') &&
        !dirty,
    ),
  );
</script>

<section id="section-drives" class="s-band">
  <div class="s-meta">
    <div class="s-meta-title-row">
      <h3 class="s-meta-title">123 云盘</h3>
    </div>
    <div class="s-meta-badges">
      <span
        class="s-pill"
        class:is-live={badge.kind === 'live'}
        class:is-warn={badge.kind === 'restart'}
      >
        {badge.label}
      </span>
      {#if dirty}
        <span class="s-pill is-dirty">未保存</span>
      {/if}
    </div>
    <p class="s-meta-desc">
      配置默认 123 云盘（<code class="mono">{draft.drive_id}</code>）的远端根目录、账号凭据与会话授权。变更账号或鉴权地址会自动清除该云盘的旧授权与目录缓存。
    </p>
  </div>

  <div class="s-surface" class:is-highlighted={dirty}>
    <article class="compartment" aria-label="123 云盘授权状态">
      <div class="compartment-head-stack">
        <div class="compartment-title-row">
          <h4 class="compartment-title">访问授权</h4>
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
        <p class="compartment-sub">管理当前会话令牌、续期状态与目录访问验证（令牌永不回显）。</p>
      </div>

      {#if driveAuthError && !driveAuth?.last_check?.error}
        <div class="banner banner-error compartment-banner" role="alert">{driveAuthError}</div>
      {/if}

      {#if driveAuthLoading && !driveAuth}
        <div class="s-skeleton-stack">
          <Skeleton width="100%" height="3.25rem" />
          <Skeleton width="100%" height="2.5rem" />
        </div>
      {:else if driveAuth}
        <dl class="telemetry-grid">
          <div class="telemetry-cell">
            <dt>令牌过期时间</dt>
            <dd class="mono tabular-nums">{formatDriveTimestamp(driveAuth.expires_at)}</dd>
          </div>
          <div class="telemetry-cell">
            <dt>Refresh Token</dt>
            <dd>{driveAuth.has_refresh_token ? '已持有' : '未持有'}</dd>
          </div>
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
            请先在下方填写并保存 123 云盘账号与密码，再执行连接测试或授权。
          </div>
        {/if}
      {/if}

      <div class="auth-actions-row">
        <div class="auth-actions-primary">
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
    </article>

    <form
      class="compartment compartment-form"
      aria-label="123 云盘凭据"
      aria-busy={disabled || undefined}
      novalidate
      onsubmit={onSubmit}
    >
      <fieldset class="s-fieldset" {disabled}>
        <div class="compartment-body">
          <div class="compartment-head">
            <div>
              <h4 class="compartment-title">账号凭据</h4>
            </div>
            <span class="compartment-note">仅保存至配置，不自动登录</span>
          </div>

          {#if sectionError}
            <div class="banner banner-error compartment-banner">{sectionError}</div>
          {/if}

          <div class="s-row-2">
            <div class="s-field">
              <label class="s-label" for="pan123-remote-path">远端目录路径</label>
              <input
                id="pan123-remote-path"
                type="text"
                class="s-input mono"
                class:is-invalid={Boolean(fieldErrors.remote_path)}
                bind:value={draft.remote_path}
                {disabled}
                placeholder="/Media"
              />
              {#if fieldErrors.remote_path}
                <p class="s-error">{fieldErrors.remote_path}</p>
              {/if}
            </div>

            <div class="s-field" style="justify-content: flex-end;">
              <label class="s-checkbox">
                <input type="checkbox" bind:checked={draft.enabled} {disabled} />
                <span>启用该云盘</span>
              </label>
            </div>
          </div>

          <div class="s-field">
            <label class="s-label" for="pan123-username">账号</label>
            <input
              id="pan123-username"
              type="text"
              class="s-input"
              class:is-invalid={Boolean(fieldErrors.username)}
              bind:value={draft.username}
              {disabled}
              placeholder="手机号或邮箱账号"
            />
            {#if fieldErrors.username}
              <p class="s-error">{fieldErrors.username}</p>
            {/if}
          </div>

          <SecretField
            id="pan123-password"
            label="密码"
            kind="password"
            field={draft.password}
            error={fieldErrors.password}
            {disabled}
            hint="密码严格只写不回显；仅修改账号或鉴权地址时留空即可保持原密码。"
            onchange={(next: SecretFieldState) => (draft.password = next)}
          />

          <div class="s-field">
            <label class="s-label" for="pan123-auth-url">鉴权服务地址</label>
            <input
              id="pan123-auth-url"
              type="url"
              class="s-input mono"
              class:is-invalid={Boolean(fieldErrors.auth_server_base_url)}
              bind:value={draft.auth_server_base_url}
              {disabled}
              placeholder="https://api.oplist.org"
            />
            {#if fieldErrors.auth_server_base_url}
              <p class="s-error">{fieldErrors.auth_server_base_url}</p>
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
</section>

<style>
  .compartment {
    padding: 20px;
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
    padding: 20px;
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

  @media (max-width: 640px) {
    .compartment,
    .compartment-body {
      padding: 16px;
    }

    .telemetry-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
