<script lang="ts">
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import type {
    BuiltinIntegrationTestTarget,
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
    onRunTest: (target: BuiltinIntegrationTestTarget) => void;
    onResetSection: (section: EditableConfigSection) => void;
    onSubmitMetadata: (e: SubmitEvent) => void;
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
    onSubmitMetadata,
  }: Props = $props();

  const metaDirty = $derived(dirtyMap.metadata);
  const metaSaving = $derived(Boolean(saving.metadata));
  const testLocked = $derived(refreshing || metaSaving || metaDirty);
</script>

<div class="settings-single-col">
  <SettingsSectionBand
    id="section-metadata"
    title="识别与元数据"
    description="统一管理 TMDB 影片元数据检索与大模型标题兜底解析。"
    badge={sectionReloadBadge('metadata', pendingRestartSections)}
    dirty={metaDirty}
    formLabel="识别与元数据"
    saving={metaSaving}
    disabled={refreshing}
    sectionError={sectionError.metadata ?? ''}
    onSubmit={onSubmitMetadata}
    onReset={() => onResetSection('metadata')}
  >
    <div class="meta-block">
      <div class="meta-block-head">
        <div class="meta-block-copy">
          <h4 class="meta-block-title">TMDB 元数据</h4>
          <p class="s-hint">用于影片与剧集识别、订阅搜索及规范目录命名。</p>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={testLocked || Boolean(testingIntegration.tmdb)}
          title={metaDirty ? '请先保存更改后再测试已保存配置' : '测试已保存 TMDB 连接'}
          onclick={() => onRunTest('tmdb')}
        >
          <CheckCircle2 size={14} />
          <span>{testingIntegration.tmdb ? '测试中...' : '测试 TMDB 连接'}</span>
        </button>
      </div>

      <SecretField
        id="tmdb-api-key"
        label="TMDB API Key"
        field={drafts.metadata.tmdb_api_key}
        error={fieldErrors.metadata?.['tmdb.api_key']}
        disabled={refreshing}
        onchange={(next: SecretFieldState) => (drafts.metadata.tmdb_api_key = next)}
      />

      <IntegrationCheckFeedback
        testing={Boolean(testingIntegration.tmdb)}
        result={integrationResults.tmdb ?? null}
      />
    </div>

    <div class="meta-block">
      <div class="meta-block-head">
        <div class="meta-block-copy">
          <h4 class="meta-block-title">大模型标题解析</h4>
          <p class="s-hint">规则解析失败时的兜底模型提取；留空则仅使用本地规则解析。</p>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={testLocked || Boolean(testingIntegration.llm)}
          title={metaDirty ? '请先保存更改后再测试已保存配置' : '测试已保存模型接口连接'}
          onclick={() => onRunTest('llm')}
        >
          <CheckCircle2 size={14} />
          <span>{testingIntegration.llm ? '测试中...' : '测试模型连接'}</span>
        </button>
      </div>

      <SecretField
        id="llm-api-key"
        label="模型 API Key"
        field={drafts.metadata.llm_api_key}
        error={fieldErrors.metadata?.['llm.api_key']}
        disabled={refreshing}
        onchange={(next: SecretFieldState) => (drafts.metadata.llm_api_key = next)}
      />

      <div class="s-row-2">
        <div class="s-field">
          <label class="s-label" for="llm-base-url">接口地址</label>
          <input
            id="llm-base-url"
            type="url"
            class="s-input mono"
            class:is-invalid={Boolean(fieldErrors.metadata?.['llm.base_url'])}
            bind:value={drafts.metadata.llm_base_url}
            disabled={refreshing}
            placeholder="https://api.openai.com/v1"
          />
          {#if fieldErrors.metadata?.['llm.base_url']}
            <p class="s-error">{fieldErrors.metadata['llm.base_url']}</p>
          {:else}
            <p class="s-hint">可选，填写兼容对话接口的服务地址。</p>
          {/if}
        </div>

        <div class="s-field">
          <label class="s-label" for="llm-model">模型名称</label>
          <input
            id="llm-model"
            type="text"
            class="s-input mono"
            class:is-invalid={Boolean(fieldErrors.metadata?.['llm.model'])}
            bind:value={drafts.metadata.llm_model}
            disabled={refreshing}
            placeholder="gpt-4o-mini"
          />
          {#if fieldErrors.metadata?.['llm.model']}
            <p class="s-error">{fieldErrors.metadata['llm.model']}</p>
          {/if}
        </div>
      </div>

      <IntegrationCheckFeedback
        testing={Boolean(testingIntegration.llm)}
        result={integrationResults.llm ?? null}
      />
    </div>
  </SettingsSectionBand>
</div>

<style>
  .meta-block {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding-top: 16px;
    border-top: 1px solid var(--color-bb-line);
  }

  .meta-block:first-child {
    padding-top: 0;
    border-top: 0;
  }

  .meta-block-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 14px;
  }

  .meta-block-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .meta-block-title {
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }
</style>
