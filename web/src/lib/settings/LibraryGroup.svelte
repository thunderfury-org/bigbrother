<script lang="ts">
  import type {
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
    onSubmitLibrary: (e: SubmitEvent) => void;
    onSubmitTmdb: (e: SubmitEvent) => void;
    onSubmitOpenai: (e: SubmitEvent) => void;
  }

  let {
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
    onSubmitLibrary,
    onSubmitTmdb,
    onSubmitOpenai,
  }: Props = $props();
</script>

<SettingsSectionBand
  id="section-library"
  title="媒体库路径"
  description="配置 123 云盘远端媒体库根目录与本地 STRM 映射目录。"
  badge={sectionReloadBadge('library', pendingRestartSections)}
  dirty={dirtyMap.library}
  formLabel="媒体库路径"
  saving={Boolean(saving.library)}
  disabled={refreshing}
  sectionError={sectionError.library ?? ''}
  onSubmit={onSubmitLibrary}
  onReset={() => onResetSection('library')}
>
  <div class="s-field">
    <label class="s-label" for="library-remote">远端目录路径</label>
    <input
      id="library-remote"
      type="text"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.library?.remote_path)}
      bind:value={drafts.library.remote_path}
      disabled={refreshing}
      placeholder="/Media"
    />
    {#if fieldErrors.library?.remote_path}
      <p class="s-error">{fieldErrors.library.remote_path}</p>
    {/if}
  </div>

  <div class="s-field">
    <label class="s-label" for="library-local">本地映射路径</label>
    <input
      id="library-local"
      type="text"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.library?.local_path)}
      bind:value={drafts.library.local_path}
      disabled={refreshing}
      placeholder="/data/strm"
    />
    {#if fieldErrors.library?.local_path}
      <p class="s-error">{fieldErrors.library.local_path}</p>
    {/if}
  </div>
</SettingsSectionBand>

<SettingsSectionBand
  id="section-tmdb"
  title="TMDB 元数据"
  description="用于影片与剧集识别、订阅搜索及规范目录命名。"
  badge={sectionReloadBadge('tmdb', pendingRestartSections)}
  dirty={dirtyMap.tmdb}
  formLabel="TMDB 元数据"
  saving={Boolean(saving.tmdb)}
  disabled={refreshing}
  sectionError={sectionError.tmdb ?? ''}
  testAction={{
    testing: Boolean(testingIntegration.tmdb),
    onTest: () => onRunTest('tmdb'),
  }}
  onSubmit={onSubmitTmdb}
  onReset={() => onResetSection('tmdb')}
>
  <SecretField
    id="tmdb-api-key"
    label="TMDB API Key"
    field={drafts.tmdb.api_key}
    error={fieldErrors.tmdb?.api_key}
    disabled={refreshing}
    onchange={(next: SecretFieldState) => (drafts.tmdb.api_key = next)}
  />

  <IntegrationCheckFeedback
    testing={Boolean(testingIntegration.tmdb)}
    result={integrationResults.tmdb ?? null}
  />
</SettingsSectionBand>

<SettingsSectionBand
  id="section-openai"
  title="OpenAI 标题解析"
  description="规则解析失败时的兜底模型提取；留空则仅使用本地规则解析。"
  badge={sectionReloadBadge('openai', pendingRestartSections)}
  dirty={dirtyMap.openai}
  formLabel="OpenAI 标题解析"
  saving={Boolean(saving.openai)}
  disabled={refreshing}
  sectionError={sectionError.openai ?? ''}
  testAction={{
    testing: Boolean(testingIntegration.openai),
    onTest: () => onRunTest('openai'),
  }}
  onSubmit={onSubmitOpenai}
  onReset={() => onResetSection('openai')}
>
  <SecretField
    id="openai-api-key"
    label="API Key"
    field={drafts.openai.api_key}
    error={fieldErrors.openai?.api_key}
    disabled={refreshing}
    onchange={(next: SecretFieldState) => (drafts.openai.api_key = next)}
  />

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for="openai-base-url">接口地址</label>
      <input
        id="openai-base-url"
        type="url"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.openai?.base_url)}
        bind:value={drafts.openai.base_url}
        disabled={refreshing}
        placeholder="https://api.openai.com/v1"
      />
      {#if fieldErrors.openai?.base_url}
        <p class="s-error">{fieldErrors.openai.base_url}</p>
      {:else}
        <p class="s-hint">可选，兼容 OpenAI 协议的代理地址。</p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for="openai-model">模型名称</label>
      <input
        id="openai-model"
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.openai?.model)}
        bind:value={drafts.openai.model}
        disabled={refreshing}
        placeholder="gpt-4o-mini"
      />
      {#if fieldErrors.openai?.model}
        <p class="s-error">{fieldErrors.openai.model}</p>
      {/if}
    </div>
  </div>

  <IntegrationCheckFeedback
    testing={Boolean(testingIntegration.openai)}
    result={integrationResults.openai ?? null}
  />
</SettingsSectionBand>
