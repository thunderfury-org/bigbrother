<script lang="ts">
  import type {
    DriveAuthStatus,
    EditableConfigSection,
    IntegrationCheckResult,
    IntegrationTestTarget,
  } from '../api';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import SecretField from '../SecretField.svelte';
  import {
    sectionReloadBadge,
    type DirtySectionsMap,
    type DriveAuthMap,
    type DriveDraft,
    type SecretFieldState,
    type SettingsDrafts,
  } from '../settingsState';
  import DrivesSection from './DrivesSection.svelte';
  import SettingsSectionBand from './SettingsSectionBand.svelte';
  import './settings.css';

  interface Props {
    drafts: SettingsDrafts;
    pendingRestartSections: readonly string[];
    dirtyMap: DirtySectionsMap;
    dirtyDrives: Record<string, boolean>;
    saving: Partial<Record<EditableConfigSection, boolean>>;
    savingDrives: Record<string, boolean>;
    deletingDriveId: string | null;
    reorderingDrives: boolean;
    refreshing?: boolean;
    sectionError: Partial<Record<EditableConfigSection, string>>;
    fieldErrors: Partial<Record<EditableConfigSection, Record<string, string>>>;
    driveErrors: Record<string, string>;
    driveFieldErrors: Record<string, Record<string, string>>;
    driveAuthMap: DriveAuthMap;
    createDriveDraft: DriveDraft | null;
    creatingDrive: boolean;
    createDriveError: string;
    createDriveFieldErrors: Record<string, string>;
    testingIntegration: Partial<Record<IntegrationTestTarget, boolean>>;
    integrationResults: Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>;
    onOpenCreateDrive: () => void;
    onCancelCreateDrive: () => void;
    onSubmitCreateDrive: (e: SubmitEvent) => void;
    onDriveAuthAction: (driveId: string, action: 'test' | 'reauthorize' | 'clear') => void;
    onDriveQrStatus?: (
      driveId: string,
      status: DriveAuthStatus | null,
      confirmed: boolean,
    ) => void | Promise<void>;
    onMoveDrive: (index: number, direction: 'up' | 'down') => void;
    onDeleteDrive: (driveId: string) => void;
    onSubmitDrive: (driveId: string, e: SubmitEvent) => void;
    onResetDrive: (driveId: string) => void;
    onRunTest: (target: IntegrationTestTarget) => void;
    onResetSection: (section: EditableConfigSection) => void;
    onSubmitPan1: (e: SubmitEvent) => void;
    onSubmitPan115: (e: SubmitEvent) => void;
  }

  let {
    drafts = $bindable(),
    pendingRestartSections,
    dirtyMap,
    dirtyDrives,
    saving,
    savingDrives,
    deletingDriveId,
    reorderingDrives,
    refreshing = false,
    sectionError,
    fieldErrors,
    driveErrors,
    driveFieldErrors,
    driveAuthMap,
    createDriveDraft = $bindable(),
    creatingDrive,
    createDriveError,
    createDriveFieldErrors,
    testingIntegration,
    integrationResults,
    onOpenCreateDrive,
    onCancelCreateDrive,
    onSubmitCreateDrive,
    onDriveAuthAction,
    onDriveQrStatus,
    onMoveDrive,
    onDeleteDrive,
    onSubmitDrive,
    onResetDrive,
    onRunTest,
    onResetSection,
    onSubmitPan1,
    onSubmitPan115,
  }: Props = $props();
</script>

<DrivesSection
  bind:driveDrafts={drafts.drives}
  badge={sectionReloadBadge('drives', pendingRestartSections)}
  anyDriveDirty={dirtyMap.drives}
  {dirtyDrives}
  {savingDrives}
  {deletingDriveId}
  {reorderingDrives}
  disabled={refreshing}
  {driveErrors}
  {driveFieldErrors}
  {driveAuthMap}
  bind:createDraft={createDriveDraft}
  {creatingDrive}
  createError={createDriveError}
  createFieldErrors={createDriveFieldErrors}
  onOpenCreate={onOpenCreateDrive}
  onCancelCreate={onCancelCreateDrive}
  onSubmitCreate={onSubmitCreateDrive}
  onAuthAction={onDriveAuthAction}
  onQrStatus={onDriveQrStatus}
  {onMoveDrive}
  {onDeleteDrive}
  {onSubmitDrive}
  {onResetDrive}
/>

<SettingsSectionBand
  id="section-pan1"
  title="123 分享社区"
  description="用于搜索社区帖子并在导入时回复解锁隐藏分享链接。"
  badge={sectionReloadBadge('pan1', pendingRestartSections)}
  dirty={dirtyMap.pan1}
  formLabel="123 分享社区"
  saving={Boolean(saving.pan1)}
  disabled={refreshing}
  sectionError={sectionError.pan1 ?? ''}
  testAction={{
    testing: Boolean(testingIntegration.pan1),
    onTest: () => onRunTest('pan1'),
  }}
  onSubmit={onSubmitPan1}
  onReset={() => onResetSection('pan1')}
>
  <div class="s-field">
    <label class="s-label" for="pan1-base-url">社区地址</label>
    <input
      id="pan1-base-url"
      type="url"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.pan1?.base_url)}
      bind:value={drafts.pan1.base_url}
      disabled={refreshing}
      placeholder="https://123panfx.com"
    />
    {#if fieldErrors.pan1?.base_url}
      <p class="s-error">{fieldErrors.pan1.base_url}</p>
    {/if}
  </div>

  <SecretField
    id="pan1-cookie"
    label="会话 Cookie"
    field={drafts.pan1.cookie}
    error={fieldErrors.pan1?.cookie}
    disabled={refreshing}
    hint="用于访问需要登录或回复可见的帖子；留空保持不变。"
    onchange={(next: SecretFieldState) => (drafts.pan1.cookie = next)}
  />

  <div class="s-field">
    <label class="s-label" for="pan1-reply">自动回复文案</label>
    <input
      id="pan1-reply"
      type="text"
      class="s-input"
      class:is-invalid={Boolean(fieldErrors.pan1?.reply_message)}
      bind:value={drafts.pan1.reply_message}
      disabled={refreshing}
      placeholder="感谢分享，太棒了！"
    />
    {#if fieldErrors.pan1?.reply_message}
      <p class="s-error">{fieldErrors.pan1.reply_message}</p>
    {/if}
  </div>

  <IntegrationCheckFeedback
    testing={Boolean(testingIntegration.pan1)}
    result={integrationResults.pan1 ?? null}
  />
</SettingsSectionBand>

<SettingsSectionBand
  id="section-pan115"
  title="115 分享解析"
  description="匿名解析公开 115 分享链接，可配置请求限流间隔以降低风控概率。"
  badge={sectionReloadBadge('pan115', pendingRestartSections)}
  dirty={dirtyMap.pan115}
  formLabel="115 分享解析"
  saving={Boolean(saving.pan115)}
  disabled={refreshing}
  sectionError={sectionError.pan115 ?? ''}
  onSubmit={onSubmitPan115}
  onReset={() => onResetSection('pan115')}
>
  <div class="s-field">
    <label class="s-label" for="pan115-interval">请求最小间隔（毫秒）</label>
    <input
      id="pan115-interval"
      type="number"
      min="0"
      max="60000"
      class="s-input mono tabular-nums"
      class:is-invalid={Boolean(fieldErrors.pan115?.request_interval_ms)}
      bind:value={drafts.pan115.request_interval_ms}
      disabled={refreshing}
    />
    {#if fieldErrors.pan115?.request_interval_ms}
      <p class="s-error">{fieldErrors.pan115.request_interval_ms}</p>
    {:else}
      <p class="s-hint">允许范围 0 至 60000 毫秒。</p>
    {/if}
  </div>
</SettingsSectionBand>
