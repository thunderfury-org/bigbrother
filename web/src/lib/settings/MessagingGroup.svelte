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
    onSubmitTelegram: (e: SubmitEvent) => void;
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
    onSubmitTelegram,
  }: Props = $props();
</script>

<div class="settings-single-col">
<SettingsSectionBand
  id="section-telegram"
  title="Telegram 机器人"
  description="接收私聊与频道媒体来源并推送导入结果；Bot Token 留空时保持静默待命。"
  badge={sectionReloadBadge('telegram', pendingRestartSections)}
  dirty={dirtyMap.telegram}
  formLabel="Telegram 机器人"
  saving={Boolean(saving.telegram)}
  disabled={refreshing}
  sectionError={sectionError.telegram ?? ''}
  testAction={{
    testing: Boolean(testingIntegration.telegram),
    onTest: () => onRunTest('telegram'),
  }}
  onSubmit={onSubmitTelegram}
  onReset={() => onResetSection('telegram')}
>
  <SecretField
    id="telegram-bot-token"
    label="Bot Token"
    field={drafts.telegram.bot_token}
    error={fieldErrors.telegram?.bot_token}
    disabled={refreshing}
    hint="为空时保持静默待命，不轮询也不刷屏重试日志。"
    onchange={(next: SecretFieldState) => (drafts.telegram.bot_token = next)}
  />

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for="telegram-user-id">操作者 User ID</label>
      <input
        id="telegram-user-id"
        type="number"
        min="0"
        class="s-input mono tabular-nums"
        class:is-invalid={Boolean(fieldErrors.telegram?.user_id)}
        bind:value={drafts.telegram.user_id}
        disabled={refreshing}
      />
      {#if fieldErrors.telegram?.user_id}
        <p class="s-error">{fieldErrors.telegram.user_id}</p>
      {:else}
        <p class="s-hint">仅允许非负整数。</p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for="telegram-api-url">自定义 Bot API 地址</label>
      <input
        id="telegram-api-url"
        type="url"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.telegram?.api_url)}
        bind:value={drafts.telegram.api_url}
        disabled={refreshing}
        placeholder="https://api.telegram.org"
      />
      {#if fieldErrors.telegram?.api_url}
        <p class="s-error">{fieldErrors.telegram.api_url}</p>
      {:else}
        <p class="s-hint">可选，留空使用官方默认地址。</p>
      {/if}
    </div>
  </div>

  <IntegrationCheckFeedback
    testing={Boolean(testingIntegration.telegram)}
    result={integrationResults.telegram ?? null}
  />
</SettingsSectionBand>
</div>
