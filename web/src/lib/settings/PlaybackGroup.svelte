<script lang="ts">
  import type {
    ConfigResponse,
    EditableConfigSection,
    IntegrationCheckResult,
    IntegrationTestTarget,
  } from '../api';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import SecretField from '../SecretField.svelte';
  import {
    sectionReloadBadge,
    type DirtySectionsMap,
    type SecretFieldState,
    type SettingsDrafts,
  } from '../settingsState';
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
    onRunTest: (target: IntegrationTestTarget) => void;
    onResetSection: (section: EditableConfigSection) => void;
    onSubmitMediaServer: (e: SubmitEvent) => void;
    onSubmitEmby: (e: SubmitEvent) => void;
    onSubmitEmbyProxy: (e: SubmitEvent) => void;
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
    onSubmitMediaServer,
    onSubmitEmby,
    onSubmitEmbyProxy,
  }: Props = $props();
</script>

<div class="settings-grid">
<SettingsSectionBand
  id="section-media-server"
  title="Media Server"
  description="用于生成本地 STRM 下载重定向地址并监听播放请求。"
  badge={sectionReloadBadge('media_server', pendingRestartSections)}
  dirty={dirtyMap.media_server}
  restartPending={pendingRestartSections.includes('media_server')}
  formLabel="Media Server"
  saving={Boolean(saving.media_server)}
  disabled={refreshing}
  sectionError={sectionError.media_server ?? ''}
  onSubmit={onSubmitMediaServer}
  onReset={() => onResetSection('media_server')}
>
  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for="ms-host">监听地址</label>
      <input
        id="ms-host"
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.media_server?.host)}
        bind:value={drafts.media_server.host}
        disabled={refreshing}
      />
      {#if fieldErrors.media_server?.host}
        <p class="s-error">{fieldErrors.media_server.host}</p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for="ms-port">监听端口</label>
      <input
        id="ms-port"
        type="number"
        min="1"
        max="65535"
        class="s-input mono tabular-nums"
        class:is-invalid={Boolean(fieldErrors.media_server?.port)}
        bind:value={drafts.media_server.port}
        disabled={refreshing}
      />
      {#if fieldErrors.media_server?.port}
        <p class="s-error">{fieldErrors.media_server.port}</p>
      {/if}
    </div>
  </div>

  <div class="s-field">
    <label class="s-label" for="ms-advertise">对外广播基地址</label>
    <input
      id="ms-advertise"
      type="url"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.media_server?.advertise_base_url)}
      bind:value={drafts.media_server.advertise_base_url}
      disabled={refreshing}
      placeholder={`留空默认使用 http://${drafts.media_server.host || '0.0.0.0'}:${drafts.media_server.port || '3100'}`}
    />
    {#if fieldErrors.media_server?.advertise_base_url}
      <p class="s-error">{fieldErrors.media_server.advertise_base_url}</p>
    {:else}
      <p class="s-hint">
        当前生效地址：<span class="mono">{config.sections.media_server.effective_advertise_base_url}</span>
      </p>
    {/if}
  </div>

  <div class="s-field">
    <label class="s-label" for="ms-prefix">STRM 路径前缀</label>
    <input
      id="ms-prefix"
      type="text"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.media_server?.strm_path_prefix)}
      bind:value={drafts.media_server.strm_path_prefix}
      disabled={refreshing}
      placeholder="/d"
    />
    {#if fieldErrors.media_server?.strm_path_prefix}
      <p class="s-error">{fieldErrors.media_server.strm_path_prefix}</p>
    {/if}
  </div>
</SettingsSectionBand>

<SettingsSectionBand
  id="section-emby"
  title="Emby 增量通知"
  description="在本地 STRM 或字幕变更后主动通知 Emby 扫描对应媒体路径。"
  badge={sectionReloadBadge('emby', pendingRestartSections)}
  dirty={dirtyMap.emby}
  formLabel="Emby 增量通知"
  saving={Boolean(saving.emby)}
  disabled={refreshing}
  sectionError={sectionError.emby ?? ''}
  toggle={{
    id: 'emby-enable',
    label: '启用增量通知',
    checked: drafts.emby.enable,
    onChange: (checked) => (drafts.emby.enable = checked),
  }}
  testAction={{
    testing: Boolean(testingIntegration.emby),
    onTest: () => onRunTest('emby'),
  }}
  onSubmit={onSubmitEmby}
  onReset={() => onResetSection('emby')}
>
  <div class="s-field">
    <label class="s-label" for="emby-server-url">服务地址</label>
    <input
      id="emby-server-url"
      type="url"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.emby?.server_url)}
      bind:value={drafts.emby.server_url}
      disabled={refreshing}
      placeholder="http://127.0.0.1:8096"
    />
    {#if fieldErrors.emby?.server_url}
      <p class="s-error">{fieldErrors.emby.server_url}</p>
    {/if}
  </div>

  <SecretField
    id="emby-api-key"
    label="Emby API Key"
    field={drafts.emby.api_key}
    error={fieldErrors.emby?.api_key}
    disabled={refreshing}
    hint={drafts.emby.enable ? '启用通知时必填。' : '未启用时可先预填保存并测试连通性。'}
    onchange={(next: SecretFieldState) => (drafts.emby.api_key = next)}
  />

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for="emby-local-prefix">本机路径前缀</label>
      <input
        id="emby-local-prefix"
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(
          fieldErrors.emby?.local_prefix ?? fieldErrors.emby?.['path_mapping.local_prefix'],
        )}
        bind:value={drafts.emby.local_prefix}
        disabled={refreshing}
        placeholder="/data/media"
      />
      {#if fieldErrors.emby?.local_prefix ?? fieldErrors.emby?.['path_mapping.local_prefix']}
        <p class="s-error">
          {fieldErrors.emby?.local_prefix ?? fieldErrors.emby?.['path_mapping.local_prefix']}
        </p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for="emby-remote-prefix">Emby 路径前缀</label>
      <input
        id="emby-remote-prefix"
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(
          fieldErrors.emby?.emby_prefix ?? fieldErrors.emby?.['path_mapping.emby_prefix'],
        )}
        bind:value={drafts.emby.emby_prefix}
        disabled={refreshing}
        placeholder="/media"
      />
      {#if fieldErrors.emby?.emby_prefix ?? fieldErrors.emby?.['path_mapping.emby_prefix']}
        <p class="s-error">
          {fieldErrors.emby?.emby_prefix ?? fieldErrors.emby?.['path_mapping.emby_prefix']}
        </p>
      {/if}
    </div>
  </div>

  <IntegrationCheckFeedback
    testing={Boolean(testingIntegration.emby)}
    result={integrationResults.emby ?? null}
  />
</SettingsSectionBand>

<SettingsSectionBand
  id="section-emby-proxy"
  title="Emby 播放代理"
  description="反向代理 Emby 并将本地 STRM 直链改写为网盘真实下载地址（302 重定向）。"
  badge={sectionReloadBadge('emby_proxy', pendingRestartSections)}
  dirty={dirtyMap.emby_proxy}
  restartPending={pendingRestartSections.includes('emby_proxy')}
  formLabel="Emby 播放代理"
  saving={Boolean(saving.emby_proxy)}
  disabled={refreshing}
  sectionError={sectionError.emby_proxy ?? ''}
  toggle={{
    id: 'emby-proxy-enable',
    label: '启用播放代理',
    checked: drafts.emby_proxy.enable,
    onChange: (checked) => (drafts.emby_proxy.enable = checked),
  }}
  onSubmit={onSubmitEmbyProxy}
  onReset={() => onResetSection('emby_proxy')}
>
  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for="emby-proxy-host">监听地址</label>
      <input
        id="emby-proxy-host"
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.emby_proxy?.host)}
        bind:value={drafts.emby_proxy.host}
        disabled={refreshing}
      />
      {#if fieldErrors.emby_proxy?.host}
        <p class="s-error">{fieldErrors.emby_proxy.host}</p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for="emby-proxy-port">监听端口</label>
      <input
        id="emby-proxy-port"
        type="number"
        min="1"
        max="65535"
        class="s-input mono tabular-nums"
        class:is-invalid={Boolean(fieldErrors.emby_proxy?.port)}
        bind:value={drafts.emby_proxy.port}
        disabled={refreshing}
      />
      {#if fieldErrors.emby_proxy?.port}
        <p class="s-error">{fieldErrors.emby_proxy.port}</p>
      {/if}
    </div>
  </div>

  <div class="s-field">
    <label class="s-label" for="emby-proxy-upstream">上游 Emby 地址</label>
    <input
      id="emby-proxy-upstream"
      type="url"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.emby_proxy?.upstream_base_url)}
      bind:value={drafts.emby_proxy.upstream_base_url}
      disabled={refreshing}
      placeholder="http://127.0.0.1:8096"
    />
    {#if fieldErrors.emby_proxy?.upstream_base_url}
      <p class="s-error">{fieldErrors.emby_proxy.upstream_base_url}</p>
    {/if}
  </div>

  <SecretField
    id="emby-proxy-api-key"
    label="Emby API Key"
    field={drafts.emby_proxy.api_key}
    error={fieldErrors.emby_proxy?.api_key}
    disabled={refreshing}
    hint="可选，用于向 Emby 上游鉴权。"
    onchange={(next: SecretFieldState) => (drafts.emby_proxy.api_key = next)}
  />
</SettingsSectionBand>

<SettingsSectionBand
  id="section-console"
  title="Web 控制台"
  description="展示当前 Web 控制台自身的 HTTP 监听参数。"
  badge={sectionReloadBadge('console', pendingRestartSections)}
>
  <dl class="console-grid">
    <div class="console-cell">
      <dt>运行状态</dt>
      <dd>{config.sections.console.enable ? '已启用' : '未启用'}</dd>
    </div>
    <div class="console-cell">
      <dt>监听地址</dt>
      <dd class="mono">{config.sections.console.host}</dd>
    </div>
    <div class="console-cell">
      <dt>监听端口</dt>
      <dd class="mono tabular-nums">{config.sections.console.port}</dd>
    </div>
  </dl>

  <p class="console-note">
    为避免误关闭控制台或改错端口导致无法访问，Web 端不支持修改控制台监听参数。如需调整，请直接编辑
    <code class="mono">{config.config_path}</code>
    并重启服务。
  </p>
</SettingsSectionBand>
</div>

<style>
  .console-grid {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .console-cell {
    padding: 10px 12px;
    border: 1px solid var(--color-bb-line);
    border-radius: 7px;
    background: var(--color-bb-surface-subtle);
    min-width: 0;
  }

  .console-cell dt {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--color-bb-muted);
    margin-bottom: 4px;
  }

  .console-cell dd {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
    overflow-wrap: anywhere;
  }

  .console-note {
    margin: 0;
    padding: 11px 13px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
    font-size: 12px;
    line-height: 1.6;
    color: var(--color-bb-muted);
    overflow-wrap: anywhere;
  }

  .console-note code {
    color: var(--color-bb-ink-strong);
  }

  @media (max-width: 768px) {
    .console-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
