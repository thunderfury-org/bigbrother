<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type {
    IntegrationCheckResult,
    IntegrationTestTarget,
  } from '../api';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import SecretField from '../SecretField.svelte';
  import {
    notificationProviderLabel,
    sectionReloadBadge,
    type NotificationDraft,
    type SecretFieldState,
    type SettingsDrafts,
  } from '../settingsState';
  import ConfirmDialog from '../ui/ConfirmDialog.svelte';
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
    onCancelCreateNotification,
    onSubmitCreateNotification,
    onSubmitNotification,
    onResetNotification,
    onDeleteNotification,
  }: Props = $props();

  let confirmingDeleteChannel = $state<NotificationDraft | null>(null);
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
          用于推送导入结果、订阅命中与系统异常提醒；与消息源长轮询解耦，后续将扩展 ntfy 等其他通知方式。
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
            <p class="s-card-desc">当前支持 Telegram 推送，后续版本将陆续支持 ntfy 等通知协议。</p>
          </div>
        </header>

        <div class="s-surface-body">
          {#if createNotificationError}
            <div class="banner banner-error surface-error">{createNotificationError}</div>
          {/if}

          <div class="s-row-2">
            <div class="s-field">
              <label class="s-label" for="new-notify-id">渠道 ID</label>
              <input
                id="new-notify-id"
                type="text"
                class="s-input mono"
                class:is-invalid={Boolean(createNotificationFieldErrors.id)}
                bind:value={createNotificationDraft.channel_id}
              />
              {#if createNotificationFieldErrors.id}
                <p class="s-error">{createNotificationFieldErrors.id}</p>
              {/if}
            </div>

            <div class="s-field">
              <label class="s-label" for="new-notify-name">渠道名称</label>
              <input
                id="new-notify-name"
                type="text"
                class="s-input"
                bind:value={createNotificationDraft.name}
                placeholder="Telegram 通知"
              />
            </div>
          </div>

          <div class="reuse-row">
            <div class="reuse-copy">
              <span class="s-label">复用消息源机器人凭据</span>
              <p class="s-hint">
                开启后将自动复用「来源与解析 → Telegram 消息源」中的 Bot Token 与 API 地址，即使关闭长轮询也可发送推送。
              </p>
            </div>
            <label class="bb-switch" for="new-notify-use-source" title="复用消息源机器人凭据">
              <input
                id="new-notify-use-source"
                type="checkbox"
                class="bb-switch-input"
                aria-label="复用消息源机器人凭据"
                bind:checked={createNotificationDraft.use_source_bot}
              />
              <span class="bb-switch-track" aria-hidden="true">
                <span class="bb-switch-thumb"></span>
              </span>
            </label>
          </div>

          <div class="s-field">
            <label class="s-label" for="new-notify-chat-id">目标 Chat ID</label>
            <input
              id="new-notify-chat-id"
              type="number"
              step="1"
              class="s-input mono tabular-nums"
              class:is-invalid={Boolean(createNotificationFieldErrors.chat_id)}
              bind:value={createNotificationDraft.chat_id}
            />
            {#if createNotificationFieldErrors.chat_id}
              <p class="s-error">{createNotificationFieldErrors.chat_id}</p>
            {:else}
              <p class="s-hint">
                {createNotificationDraft.use_source_bot
                  ? '填 0 将默认发送给消息源中的操作者 User ID；也可填写群组或频道负数 ID。'
                  : '填写接收通知的用户 ID，或群组、频道的负数 ID。'}
              </p>
            {/if}
          </div>

          {#if !createNotificationDraft.use_source_bot}
            <SecretField
              id="new-notify-bot-token"
              label="独立 Bot Token"
              field={createNotificationDraft.bot_token}
              error={createNotificationFieldErrors.bot_token}
              disabled={refreshing || creatingNotification}
              onchange={(next: SecretFieldState) => {
                if (createNotificationDraft) createNotificationDraft.bot_token = next;
              }}
            />

            <div class="s-field">
              <label class="s-label" for="new-notify-api-url">自定义 Bot API 地址</label>
              <input
                id="new-notify-api-url"
                type="url"
                class="s-input mono"
                class:is-invalid={Boolean(createNotificationFieldErrors.api_url)}
                bind:value={createNotificationDraft.api_url}
                placeholder="https://api.telegram.org"
              />
              {#if createNotificationFieldErrors.api_url}
                <p class="s-error">{createNotificationFieldErrors.api_url}</p>
              {/if}
            </div>
          {/if}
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
      <p class="notify-empty-sub">添加 Telegram 等通知渠道后，可在导入或订阅完成时主动发送通知。</p>
    </div>
  {:else if drafts.notifications.length > 0}
    <div class="settings-grid">
      {#each drafts.notifications as channel (channel.channel_id)}
        {@const channelId = channel.channel_id}
        {@const testKey = `notification:${channelId}` as IntegrationTestTarget}
        {@const channelLabel = channel.name.trim() || channelId}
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

          <div class="s-row-2">
            <div class="s-field">
              <label class="s-label" for={`notify-name-${channelId}`}>渠道名称</label>
              <input
                id={`notify-name-${channelId}`}
                type="text"
                class="s-input"
                class:is-invalid={Boolean(notificationFieldErrors[channelId]?.name)}
                bind:value={channel.name}
                disabled={refreshing}
                placeholder="Telegram 通知"
              />
            </div>

            <div class="s-field">
              <label class="s-label" for={`notify-chat-id-${channelId}`}>目标 Chat ID</label>
              <input
                id={`notify-chat-id-${channelId}`}
                type="number"
                step="1"
                class="s-input mono tabular-nums"
                class:is-invalid={Boolean(notificationFieldErrors[channelId]?.chat_id)}
                bind:value={channel.chat_id}
                disabled={refreshing}
              />
              {#if notificationFieldErrors[channelId]?.chat_id}
                <p class="s-error">{notificationFieldErrors[channelId].chat_id}</p>
              {:else}
                <p class="s-hint">支持个人用户 ID 或群组、频道负数 ID。</p>
              {/if}
            </div>
          </div>

          <div class="reuse-row">
            <div class="reuse-copy">
              <span class="s-label">复用消息源机器人凭据</span>
              <p class="s-hint">
                {#if channel.use_source_bot}
                  当前复用「Telegram 消息源」凭据（{sourceTelegramBotConfigured
                    ? 'Bot Token 已配置'
                    : 'Bot Token 待配置'}）；关闭长轮询时仍可发送通知。
                {:else}
                  当前使用此渠道独立配置的 Bot Token 与接口地址。
                {/if}
              </p>
            </div>
            <label
              class="bb-switch"
              for={`notify-use-source-${channelId}`}
              title="复用消息源机器人凭据"
            >
              <input
                id={`notify-use-source-${channelId}`}
                type="checkbox"
                class="bb-switch-input"
                aria-label="复用消息源机器人凭据"
                bind:checked={channel.use_source_bot}
                disabled={refreshing}
              />
              <span class="bb-switch-track" aria-hidden="true">
                <span class="bb-switch-thumb"></span>
              </span>
            </label>
          </div>

          {#if !channel.use_source_bot}
            <SecretField
              id={`notify-bot-token-${channelId}`}
              label="独立 Bot Token"
              field={channel.bot_token}
              error={notificationFieldErrors[channelId]?.bot_token}
              disabled={refreshing}
              onchange={(next: SecretFieldState) => (channel.bot_token = next)}
            />

            <div class="s-field">
              <label class="s-label" for={`notify-api-url-${channelId}`}>自定义 Bot API 地址</label>
              <input
                id={`notify-api-url-${channelId}`}
                type="url"
                class="s-input mono"
                class:is-invalid={Boolean(notificationFieldErrors[channelId]?.api_url)}
                bind:value={channel.api_url}
                disabled={refreshing}
                placeholder="https://api.telegram.org"
              />
              {#if notificationFieldErrors[channelId]?.api_url}
                <p class="s-error">{notificationFieldErrors[channelId].api_url}</p>
              {/if}
            </div>
          {/if}

          <IntegrationCheckFeedback
            testing={Boolean(testingIntegration[testKey])}
            result={integrationResults[testKey] ?? null}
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

  .reuse-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px 16px;
    padding: 12px 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .reuse-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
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
