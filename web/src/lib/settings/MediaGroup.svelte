<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';
  import Dices from '@lucide/svelte/icons/dices';
  import type {
    BuiltinIntegrationTestTarget,
    ConfigResponse,
    EditableConfigSection,
    IntegrationCheckResult,
    IntegrationTestTarget,
  } from '../api';
  import { copyToClipboard } from '../clipboard';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import SecretField from '../SecretField.svelte';
  import {
    buildEmbyWebhookCallbackUrl,
    generateWebhookToken,
    sectionReloadBadge,
    setSecretInput,
    type DirtySectionsMap,
    type SecretFieldState,
    type SettingsDrafts,
  } from '../settingsState';
  import { toasts } from '../toast.svelte';
  import SettingsSectionBand from './SettingsSectionBand.svelte';
  import './settings.css';

  interface Props {
    config: ConfigResponse;
    drafts: SettingsDrafts;
    pendingRestartSections: readonly string[];
    dirtyMap: DirtySectionsMap;
    saving: Partial<Record<EditableConfigSection, boolean>>;
    refreshing?: boolean;
    sectionError: Partial<Record<EditableConfigSection, string>>;
    fieldErrors: Partial<Record<EditableConfigSection, Record<string, string>>>;
    testingIntegration: Partial<Record<IntegrationTestTarget, boolean>>;
    integrationResults: Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>;
    onRunTest: (target: BuiltinIntegrationTestTarget) => void;
    onResetSection: (section: EditableConfigSection) => void;
    onSubmitMediaLocal: (e: SubmitEvent) => void;
    onSubmitMediaServer: (e: SubmitEvent) => void;
    onSubmitMediaEmby: (e: SubmitEvent) => void;
  }

  let {
    config,
    drafts = $bindable(),
    pendingRestartSections,
    dirtyMap,
    saving,
    refreshing = false,
    sectionError,
    fieldErrors,
    testingIntegration,
    integrationResults,
    onRunTest,
    onResetSection,
    onSubmitMediaLocal,
    onSubmitMediaServer,
    onSubmitMediaEmby,
  }: Props = $props();

  const proxyBadge = $derived(sectionReloadBadge('media.emby.proxy', pendingRestartSections));
  const browserOrigin = typeof window !== 'undefined' ? window.location.origin : '';
  const webhookPreview = $derived(
    buildEmbyWebhookCallbackUrl(browserOrigin, drafts.media_emby.webhook_token, {
      host: config.sections.console.host,
      port: config.sections.console.port,
    }),
  );
  let webhookUrlCopied = $state(false);
  let webhookCopyTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    return () => {
      if (webhookCopyTimer) {
        clearTimeout(webhookCopyTimer);
        webhookCopyTimer = null;
      }
    };
  });

  async function copyWebhookUrl() {
    try {
      await copyToClipboard(webhookPreview.url);
      webhookUrlCopied = true;
      toasts.success('已复制回调地址');
      if (webhookCopyTimer) {
        clearTimeout(webhookCopyTimer);
      }
      webhookCopyTimer = setTimeout(() => {
        webhookUrlCopied = false;
        webhookCopyTimer = null;
      }, 2000);
    } catch {
      toasts.error('复制失败，请手动复制回调地址');
    }
  }

  function handleGenerateWebhookToken() {
    try {
      const token = generateWebhookToken();
      drafts.media_emby.webhook_token = setSecretInput(drafts.media_emby.webhook_token, token);
      toasts.info('已生成随机回调密钥，可先复制回调地址再保存更改');
    } catch (err) {
      toasts.error(err instanceof Error ? err.message : '生成随机密钥失败，请手动输入');
    }
  }
</script>

<div class="media-stack">
  <div class="settings-grid">
    <SettingsSectionBand
      id="section-media-local"
      title="媒体库路径"
      description="配置所有网盘统一映射的本地 STRM 与字幕根目录。"
      badge={sectionReloadBadge('media.local', pendingRestartSections)}
      dirty={dirtyMap['media.local']}
      formLabel="媒体库路径"
      saving={Boolean(saving['media.local'])}
      disabled={refreshing}
      sectionError={sectionError['media.local'] ?? ''}
      onSubmit={onSubmitMediaLocal}
      onReset={() => onResetSection('media.local')}
    >
      <div class="s-field">
        <label class="s-label" for="media-local-path">本地映射路径</label>
        <input
          id="media-local-path"
          type="text"
          class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.local']?.local_path) }]}
          bind:value={drafts.media_local.local_path}
          disabled={refreshing}
          placeholder="/data/strm"
        />
        {#if fieldErrors['media.local']?.local_path}
          <p class="s-error">{fieldErrors['media.local'].local_path}</p>
        {/if}
      </div>
    </SettingsSectionBand>

    <SettingsSectionBand
      id="section-media-server"
      title="Media Server"
      description="用于生成本地 STRM 下载重定向地址并监听播放请求。"
      badge={sectionReloadBadge('media.server', pendingRestartSections)}
      dirty={dirtyMap['media.server']}
      restartPending={pendingRestartSections.includes('media.server')}
      formLabel="Media Server"
      saving={Boolean(saving['media.server'])}
      disabled={refreshing}
      sectionError={sectionError['media.server'] ?? ''}
      onSubmit={onSubmitMediaServer}
      onReset={() => onResetSection('media.server')}
    >
      <div class="s-row-2">
        <div class="s-field">
          <label class="s-label" for="ms-host">监听地址</label>
          <input
            id="ms-host"
            type="text"
            class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.server']?.host) }]}
            bind:value={drafts.media_server.host}
            disabled={refreshing}
          />
          {#if fieldErrors['media.server']?.host}
            <p class="s-error">{fieldErrors['media.server'].host}</p>
          {/if}
        </div>

        <div class="s-field">
          <label class="s-label" for="ms-port">监听端口</label>
          <input
            id="ms-port"
            type="number"
            min="1"
            max="65535"
            class={['s-input mono tabular-nums', { "is-invalid": Boolean(fieldErrors['media.server']?.port) }]}
            bind:value={drafts.media_server.port}
            disabled={refreshing}
          />
          {#if fieldErrors['media.server']?.port}
            <p class="s-error">{fieldErrors['media.server'].port}</p>
          {/if}
        </div>
      </div>

      <div class="s-field">
        <label class="s-label" for="ms-advertise">对外广播基地址</label>
        <input
          id="ms-advertise"
          type="url"
          class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.server']?.advertise_base_url) }]}
          bind:value={drafts.media_server.advertise_base_url}
          disabled={refreshing}
          placeholder={`留空默认使用 http://${drafts.media_server.host || '0.0.0.0'}:${drafts.media_server.port || '3100'}`}
        />
        {#if fieldErrors['media.server']?.advertise_base_url}
          <p class="s-error">{fieldErrors['media.server'].advertise_base_url}</p>
        {:else}
          <p class="s-hint">
            当前生效地址：<span class="mono">{config.sections.media.server.effective_advertise_base_url}</span>
          </p>
        {/if}
      </div>

      <div class="s-field">
        <label class="s-label" for="ms-prefix">STRM 路径前缀</label>
        <input
          id="ms-prefix"
          type="text"
          class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.server']?.strm_path_prefix) }]}
          bind:value={drafts.media_server.strm_path_prefix}
          disabled={refreshing}
          placeholder="/d"
        />
        {#if fieldErrors['media.server']?.strm_path_prefix}
          <p class="s-error">{fieldErrors['media.server'].strm_path_prefix}</p>
        {/if}
      </div>
    </SettingsSectionBand>
  </div>

  <SettingsSectionBand
    id="section-media-emby"
    title="Emby 联动与代理"
    description="支持媒体变更增量通知、播放直链 302 代理与新媒体入库回调推送；增量通知与播放代理共用同一组服务地址与 API Key。"
    badge={sectionReloadBadge('media.emby', pendingRestartSections)}
    dirty={dirtyMap['media.emby']}
    restartPending={pendingRestartSections.includes('media.emby.proxy')}
    formLabel="Emby 联动与代理"
    saving={Boolean(saving['media.emby'])}
    disabled={refreshing}
    sectionError={sectionError['media.emby'] ?? ''}
    testAction={{
      testing: Boolean(testingIntegration.emby),
      onTest: () => onRunTest('emby'),
    }}
    onSubmit={onSubmitMediaEmby}
    onReset={() => onResetSection('media.emby')}
  >
    <div class="emby-shared">
      <div class="s-field">
        <label class="s-label" for="emby-server-url">Emby 服务地址</label>
        <input
          id="emby-server-url"
          type="url"
          class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.emby']?.server_url) }]}
          bind:value={drafts.media_emby.server_url}
          disabled={refreshing}
          placeholder="http://127.0.0.1:8096"
        />
        {#if fieldErrors['media.emby']?.server_url}
          <p class="s-error">{fieldErrors['media.emby'].server_url}</p>
        {:else}
          <p class="s-hint">同时作为增量通知目标地址与播放代理的上游 Emby 地址，保存后立即生效。</p>
        {/if}
      </div>

      <SecretField
        id="emby-api-key"
        label="Emby API Key"
        field={drafts.media_emby.api_key}
        error={fieldErrors['media.emby']?.api_key}
        disabled={refreshing}
        hint={drafts.media_emby.notify_enable
          ? '启用增量通知时必填；同时用于向播放代理上游鉴权。'
          : '可选填；同时复用于增量通知与播放代理鉴权，保存后立即生效。'}
        onchange={(next: SecretFieldState) => (drafts.media_emby.api_key = next)}
      />

      <IntegrationCheckFeedback
        testing={Boolean(testingIntegration.emby)}
        result={integrationResults.emby ?? null}
      />
    </div>

    <div class="emby-subgrid">
      <div class={['emby-subcard', { "is-muted-sub": !drafts.media_emby.notify_enable }]}>
        <div class="emby-subhead">
          <div class="emby-subhead-copy">
            <div class="s-card-title-row">
              <h4 class="emby-subtitle">增量通知</h4>
              <span class="s-pill is-live">即时生效</span>
            </div>
            <p class="s-hint">在本地 STRM 或字幕变更后主动通知 Emby 扫描对应路径。</p>
          </div>
          <label class="bb-switch" for="emby-notify-enable" title="启用增量通知">
            <input
              id="emby-notify-enable"
              type="checkbox"
              class="bb-switch-input"
              aria-label="启用增量通知"
              bind:checked={drafts.media_emby.notify_enable}
              disabled={refreshing}
            />
            <span class="bb-switch-track" aria-hidden="true">
              <span class="bb-switch-thumb"></span>
            </span>
          </label>
        </div>

        <div class="s-row-2">
          <div class="s-field">
            <label class="s-label" for="emby-local-prefix">本机路径前缀</label>
            <input
              id="emby-local-prefix"
              type="text"
              class="s-input mono"
              bind:value={drafts.media_emby.local_prefix}
              disabled={refreshing}
              placeholder="/data/media"
            />
          </div>

          <div class="s-field">
            <label class="s-label" for="emby-remote-prefix">Emby 路径前缀</label>
            <input
              id="emby-remote-prefix"
              type="text"
              class="s-input mono"
              bind:value={drafts.media_emby.emby_prefix}
              disabled={refreshing}
              placeholder="/media"
            />
          </div>
        </div>
      </div>

      <div class={['emby-subcard', { "is-muted-sub": !drafts.media_emby.proxy_enable }]}>
        <div class="emby-subhead">
          <div class="emby-subhead-copy">
            <div class="s-card-title-row">
              <h4 class="emby-subtitle">播放代理</h4>
              <span class="s-pill is-warn">{proxyBadge.label}</span>
            </div>
            <p class="s-hint">反向代理 Emby 并将本地 STRM 直链改写为网盘真实下载地址；仅代理开关与监听端口变更需重启。</p>
          </div>
          <label class="bb-switch" for="emby-proxy-enable" title="启用播放代理">
            <input
              id="emby-proxy-enable"
              type="checkbox"
              class="bb-switch-input"
              aria-label="启用播放代理"
              bind:checked={drafts.media_emby.proxy_enable}
              disabled={refreshing}
            />
            <span class="bb-switch-track" aria-hidden="true">
              <span class="bb-switch-thumb"></span>
            </span>
          </label>
        </div>

        <div class="s-row-2">
          <div class="s-field">
            <label class="s-label" for="emby-proxy-host">监听地址</label>
            <input
              id="emby-proxy-host"
              type="text"
              class={['s-input mono', { "is-invalid": Boolean(fieldErrors['media.emby']?.['proxy.host']) }]}
              bind:value={drafts.media_emby.proxy_host}
              disabled={refreshing}
            />
            {#if fieldErrors['media.emby']?.['proxy.host']}
              <p class="s-error">{fieldErrors['media.emby']['proxy.host']}</p>
            {/if}
          </div>

          <div class="s-field">
            <label class="s-label" for="emby-proxy-port">监听端口</label>
            <input
              id="emby-proxy-port"
              type="number"
              min="1"
              max="65535"
              class={['s-input mono tabular-nums', { "is-invalid": Boolean(fieldErrors['media.emby']?.['proxy.port']) }]}
              bind:value={drafts.media_emby.proxy_port}
              disabled={refreshing}
            />
            {#if fieldErrors['media.emby']?.['proxy.port']}
              <p class="s-error">{fieldErrors['media.emby']['proxy.port']}</p>
            {/if}
          </div>
        </div>
      </div>

      <div
        class={['emby-subcard emby-subcard-wide', { "is-muted-sub": !drafts.media_emby.webhook_enable }]}
      >
        <div class="emby-subhead">
          <div class="emby-subhead-copy">
            <div class="s-card-title-row">
              <h4 class="emby-subtitle">Webhook 回调</h4>
              <span class="s-pill is-live">即时生效</span>
            </div>
            <p class="s-hint">
              接收 Emby 新媒体入库推送并转发到已启用的通知渠道，无需填写上方 Emby 地址与密钥。
            </p>
          </div>
          <label class="bb-switch" for="emby-webhook-enable" title="启用 Webhook 回调">
            <input
              id="emby-webhook-enable"
              type="checkbox"
              class="bb-switch-input"
              aria-label="启用 Webhook 回调"
              bind:checked={drafts.media_emby.webhook_enable}
              disabled={refreshing}
            />
            <span class="bb-switch-track" aria-hidden="true">
              <span class="bb-switch-thumb"></span>
            </span>
          </label>
        </div>

        <div class="s-field">
          <label class="s-label" for="emby-webhook-url">回调地址</label>
          <div class="webhook-url-row">
            <input
              id="emby-webhook-url"
              type="text"
              readonly
              aria-readonly="true"
              class="s-input mono webhook-url-input"
              value={webhookPreview.url}
              disabled={refreshing}
            />
            <button
              type="button"
              class="btn btn-ghost btn-sm webhook-copy-btn"
              disabled={refreshing}
              onclick={() => void copyWebhookUrl()}
            >
              {#if webhookUrlCopied}
                <Check size={14} />
                <span>已复制</span>
              {:else}
                <Copy size={14} />
                <span>复制地址</span>
              {/if}
            </button>
          </div>
          <p class="s-hint">{webhookPreview.hint}</p>
        </div>

        <SecretField
          id="emby-webhook-token"
          label="回调密钥"
          field={drafts.media_emby.webhook_token}
          error={fieldErrors['media.emby']?.['webhook.token']}
          disabled={refreshing}
          hint="留空表示免密接收；设置后支持通过地址参数或请求头校验。"
          onchange={(next: SecretFieldState) => (drafts.media_emby.webhook_token = next)}
        >
          {#snippet extraActions()}
            <button
              type="button"
              class="btn btn-ghost btn-sm webhook-gen-btn"
              disabled={refreshing}
              onclick={handleGenerateWebhookToken}
            >
              <Dices size={14} />
              <span>随机生成</span>
            </button>
          {/snippet}
        </SecretField>
      </div>
    </div>
  </SettingsSectionBand>
</div>

<style>
  .media-stack {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .emby-shared {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .emby-subgrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(340px, 1fr));
    gap: 14px;
    padding-top: 14px;
    border-top: 1px solid var(--color-bb-line);
  }

  .emby-subcard {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 14px 16px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
    transition: opacity 0.15s ease;
  }

  .emby-subcard.is-muted-sub {
    opacity: 0.78;
  }

  .emby-subcard.is-muted-sub:hover,
  .emby-subcard.is-muted-sub:focus-within {
    opacity: 1;
  }

  .emby-subhead {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .emby-subhead-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .emby-subtitle {
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .emby-subcard-wide {
    grid-column: 1 / -1;
  }

  .webhook-url-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .webhook-url-input {
    flex: 1;
    min-width: 0;
    overflow-x: auto;
    color: var(--color-bb-ink-secondary);
    background: var(--color-bb-surface);
  }

  .webhook-copy-btn,
  .webhook-gen-btn {
    flex-shrink: 0;
    white-space: nowrap;
  }

  @media (max-width: 640px) {
    .emby-subgrid {
      grid-template-columns: minmax(0, 1fr);
    }

    .webhook-url-row {
      flex-wrap: wrap;
    }

    .webhook-url-input {
      flex: 1 1 100%;
    }
  }
</style>
