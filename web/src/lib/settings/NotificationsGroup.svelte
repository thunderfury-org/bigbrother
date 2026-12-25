<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type {
    IntegrationCheckResult,
    IntegrationTestTarget,
    NotificationProviderKind,
  } from '../api';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import {
    notificationProviderLabel,
    sectionReloadBadge,
    suggestNotificationId,
    suggestNotificationName,
    type NotificationDraft,
    type SettingsDrafts,
  } from '../settingsState';
  import ConfirmDialog from '../ui/ConfirmDialog.svelte';
  import NotificationProviderFields from './NotificationProviderFields.svelte';
  import SettingsSectionBand from './SettingsSectionBand.svelte';
  import './settings.css';

  interface Props {
    drafts: SettingsDrafts;
    pendingRestartSections: readonly string[];
    dirtyNotifications: Record<string, boolean>;
    savingNotifications: Record<string, boolean>;
    deletingNotificationId: string | null;
    refreshing?: boolean;
    notificationErrors: Record<string, string>;
    notificationFieldErrors: Record<string, Record<string, string>>;
    createNotificationDraft: NotificationDraft | null;
    creatingNotification: boolean;
    createNotificationError: string;
    createNotificationFieldErrors: Record<string, string>;
    sourceTelegramBotConfigured: boolean;
    testingIntegration: Partial<Record<IntegrationTestTarget, boolean>>;
    integrationResults: Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>;
    onRunNotificationTest: (channelId: string) => void;
    onOpenCreateNotification: () => void;
    onClearCreateNotificationErrors?: () => void;
    onCancelCreateNotification: () => void;
    onSubmitCreateNotification: (e: SubmitEvent) => void;
    onSubmitNotification: (channelId: string, e: SubmitEvent) => void;
    onResetNotification: (channelId: string) => void;
    onDeleteNotification: (channelId: string) => void;
  }

  let {
    drafts = $bindable(),
    pendingRestartSections,
    dirtyNotifications,
    savingNotifications,
    deletingNotificationId,
    refreshing = false,
    notificationErrors,
    notificationFieldErrors,
    createNotificationDraft = $bindable(),
    creatingNotification,
    createNotificationError,
    createNotificationFieldErrors,
    sourceTelegramBotConfigured,
    testingIntegration,
    integrationResults,
    onRunNotificationTest,
    onOpenCreateNotification,
    onClearCreateNotificationErrors,
    onCancelCreateNotification,
    onSubmitCreateNotification,
    onSubmitNotification,
    onResetNotification,
    onDeleteNotification,
  }: Props = $props();

  let confirmingDeleteChannel = $state<NotificationDraft | null>(null);
  let createIdEdited = $state(false);
  let createNameEdited = $state(false);

  $effect(() => {
    if (!createNotificationDraft) {
      createIdEdited = false;
      createNameEdited = false;
    }
  });

  function handleCreateProviderChange(provider: NotificationProviderKind) {
    if (!createNotificationDraft) return;
    createNotificationDraft.provider = provider;
    onClearCreateNotificationErrors?.();
    if (!createIdEdited) {
      createNotificationDraft.channel_id = suggestNotificationId(
        provider,
        drafts.notifications.map((c) => c.channel_id),
      );
    }
    if (!createNameEdited) {
      createNotificationDraft.name = suggestNotificationName(provider, drafts.notifications);
    }
  }
</script>

<section id="section-notifications" class="notify-stack" aria-label="通知渠道">
  <div class="s-surface notify-toolbar">
    <header class="s-card-head notify-toolbar-head">
      <div class="s-card-head-main">
        <div class="s-card-title-row">
          <h3 class="s-card-title">通知渠道</h3>
          <span class="s-pill is-live">即时生效</span>
          <span class="s-pill tabular-nums">{drafts.notifications.length} 个渠道</span>
        </div>
        <p class="s-card-desc">
          用于推送导入结果、订阅命中与系统异常提醒；支持 Telegram 与 ntfy 多渠道并行发送，并与入站消息源解耦。
        </p>
      </div>

      <div class="s-card-head-right">
        <button
          type="button"
          class="btn btn-primary btn-sm"
          disabled={refreshing || creatingNotification || Boolean(createNotificationDraft)}
          onclick={onOpenCreateNotification}
        >
          <Plus size={14} />
          <span>添加通知渠道</span>
        </button>
      </div>
    </header>
  </div>

  {#if createNotificationDraft}
    <form
      class="s-surface is-highlighted"
      aria-label="添加通知渠道"
      novalidate
      onsubmit={onSubmitCreateNotification}
    >
      <fieldset class="s-fieldset" disabled={refreshing || creatingNotification}>
        <header class="s-card-head">
          <div class="s-card-head-main">
            <div class="s-card-title-row">
              <h4 class="s-card-title">新建通知渠道</h4>
              <span class="s-pill is-dirty">新建草稿</span>
            </div>
            <p class="s-card-desc">支持添加 Telegram 或 ntfy 通知渠道，保存后立即生效。</p>
          </div>
        </header>

        <div class="s-surface-body">
          {#if createNotificationError}
            <div class="banner banner-error surface-error">{createNotificationError}</div>
          {/if}

          <NotificationProviderFields
            bind:draft={createNotificationDraft}
            idPrefix="new-notify"
            fieldErrors={createNotificationFieldErrors}
            disabled={refreshing || creatingNotification}
            isCreate={true}
            {sourceTelegramBotConfigured}
            onProviderChange={handleCreateProviderChange}
            onIdInput={() => (createIdEdited = true)}
            onNameInput={() => (createNameEdited = true)}
          />
        </div>

        <div class="s-surface-footer">
          <div class="s-footer-left"></div>
          <div class="s-footer-right">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={creatingNotification}
              onclick={onCancelCreateNotification}
            >
              取消
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={creatingNotification}>
              <span>{creatingNotification ? '添加中...' : '确认添加'}</span>
            </button>
          </div>
        </div>
      </fieldset>
    </form>
  {/if}

  {#if drafts.notifications.length === 0 && !createNotificationDraft}
    <div class="s-surface notify-empty">
      <p class="notify-empty-title">尚未配置通知渠道</p>
      <p class="notify-empty-sub">添加 Telegram 或 ntfy 通知渠道后，可在导入或订阅完成时主动发送通知。</p>
    </div>
  {:else if drafts.notifications.length > 0}
    <div class="settings-grid">
      {#each drafts.notifications as channel, idx (channel.channel_id)}
        {const channelId = $derived(channel.channel_id)}
        {const testKey = $derived(`notification:${channelId}` as IntegrationTestTarget)}
        {const channelLabel = $derived(channel.name.trim() || channelId)}
        {const isNtfy = $derived(channel.provider === 'ntfy')}
        <SettingsSectionBand
          id={`section-notify-${channelId}`}
          title={channelLabel}
          description={`渠道 ID：${channelId} · ${notificationProviderLabel(channel.provider)}`}
          badge={sectionReloadBadge('notifications', pendingRestartSections)}
          dirty={Boolean(dirtyNotifications[channelId])}
          formLabel={channelLabel}
          saving={Boolean(savingNotifications[channelId])}
          disabled={refreshing || deletingNotificationId === channelId}
          sectionError={notificationErrors[channelId] ?? ''}
          toggle={{
            id: `notify-enabled-${channelId}`,
            label: '启用通知渠道',
            checked: channel.enabled,
            onChange: (checked) => (channel.enabled = checked),
          }}
          testAction={{
            testing: Boolean(testingIntegration[testKey]),
            onTest: () => onRunNotificationTest(channelId),
            title: isNtfy
              ? '测试连接将向已保存的 ntfy 主题发送一条低优先级测试推送'
              : undefined,
          }}
          onSubmit={(e) => onSubmitNotification(channelId, e)}
          onReset={() => onResetNotification(channelId)}
        >
          {#snippet extraActions()}
            <button
              type="button"
              class="btn btn-danger-ghost btn-sm"
              disabled={refreshing ||
                Boolean(savingNotifications[channelId]) ||
                deletingNotificationId === channelId}
              onclick={() => (confirmingDeleteChannel = channel)}
            >
              <Trash2 size={13} />
              <span>删除</span>
            </button>
          {/snippet}

          <NotificationProviderFields
            bind:draft={drafts.notifications[idx]}
            idPrefix={`notify-${channelId}`}
            fieldErrors={notificationFieldErrors[channelId] ?? {}}
            disabled={refreshing}
            isCreate={false}
            {sourceTelegramBotConfigured}
          />

          {#if isNtfy}
            <p class="s-hint notify-test-note">
              提示：点击「测试连接」会向已保存的 ntfy 主题实际发送一条低优先级测试推送。
            </p>
          {/if}

          <IntegrationCheckFeedback
            testing={Boolean(testingIntegration[testKey])}
            result={integrationResults[testKey] ?? null}
            testingHint={isNtfy
              ? '正在向已保存的 ntfy 主题发送一条低优先级测试推送…'
              : undefined}
          />
        </SettingsSectionBand>
      {/each}
    </div>
  {/if}
</section>

<ConfirmDialog
  open={confirmingDeleteChannel !== null}
  title="确认删除通知渠道"
  description={confirmingDeleteChannel
    ? `确定要删除通知渠道「${confirmingDeleteChannel.name || confirmingDeleteChannel.channel_id}」(${confirmingDeleteChannel.channel_id}) 吗？`
    : ''}
  confirmLabel={deletingNotificationId ? '删除中...' : '确认删除'}
  loading={Boolean(deletingNotificationId)}
  onConfirm={() => {
    const target = confirmingDeleteChannel;
    confirmingDeleteChannel = null;
    if (target) onDeleteNotification(target.channel_id);
  }}
  onCancel={() => {
    confirmingDeleteChannel = null;
  }}
/>

<style>
  .notify-stack {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .notify-toolbar-head {
    border-bottom: none;
    background: transparent;
  }

  .notify-test-note {
    padding: 8px 11px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .notify-empty {
    padding: 32px 24px;
    text-align: center;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .notify-empty-title {
    margin: 0;
    font-size: 14.5px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .notify-empty-sub {
    margin: 0;
    font-size: 12.5px;
    color: var(--color-bb-muted);
  }
</style>
