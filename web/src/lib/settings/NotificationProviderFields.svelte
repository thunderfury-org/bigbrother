<script lang="ts">
  import type { NotificationProviderKind } from '../api';
  import SecretField from '../SecretField.svelte';
  import {
    DEFAULT_NTFY_SERVER_URL,
    DEFAULT_NTFY_TITLE,
    type NotificationDraft,
    type NtfyAuthMode,
    type SecretFieldState,
  } from '../settingsState';
  import './settings.css';

  interface Props {
    draft: NotificationDraft;
    idPrefix: string;
    fieldErrors: Record<string, string>;
    disabled?: boolean;
    isCreate?: boolean;
    sourceTelegramBotConfigured: boolean;
    onProviderChange?: (provider: NotificationProviderKind) => void;
    onIdInput?: () => void;
    onNameInput?: () => void;
  }

  let {
    draft = $bindable(),
    idPrefix,
    fieldErrors,
    disabled = false,
    isCreate = false,
    sourceTelegramBotConfigured,
    onProviderChange,
    onIdInput,
    onNameInput,
  }: Props = $props();

  const AUTH_MODES: readonly { value: NtfyAuthMode; label: string }[] = [
    { value: 'none', label: '无鉴权' },
    { value: 'token', label: 'Access Token' },
    { value: 'basic', label: '用户名密码' },
  ];
</script>

{#if isCreate}
  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-provider`}>通知类型</label>
      <select
        id={`${idPrefix}-provider`}
        class="s-input"
        value={draft.provider}
        {disabled}
        onchange={(event) => {
          const next = (event.currentTarget as HTMLSelectElement).value as NotificationProviderKind;
          if (onProviderChange) {
            onProviderChange(next);
          } else {
            draft.provider = next;
          }
        }}
      >
        <option value="telegram">Telegram</option>
        <option value="ntfy">ntfy</option>
      </select>
    </div>

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-id`}>渠道 ID</label>
      <input
        id={`${idPrefix}-id`}
        type="text"
        class={['s-input mono', { 'is-invalid': Boolean(fieldErrors.id) }]}
        bind:value={draft.channel_id}
        {disabled}
        oninput={() => onIdInput?.()}
      />
      {#if fieldErrors.id}
        <p class="s-error">{fieldErrors.id}</p>
      {/if}
    </div>
  </div>
{/if}

{#if draft.provider === 'telegram'}
  {#if isCreate}
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-name`}>渠道名称</label>
      <input
        id={`${idPrefix}-name`}
        type="text"
        class="s-input"
        bind:value={draft.name}
        {disabled}
        placeholder="Telegram 通知"
        oninput={() => onNameInput?.()}
      />
    </div>
  {:else}
    <div class="s-row-2">
      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-name`}>渠道名称</label>
        <input
          id={`${idPrefix}-name`}
          type="text"
          class={['s-input', { 'is-invalid': Boolean(fieldErrors.name) }]}
          bind:value={draft.name}
          {disabled}
          placeholder="Telegram 通知"
          oninput={() => onNameInput?.()}
        />
      </div>

      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-chat-id`}>目标 Chat ID</label>
        <input
          id={`${idPrefix}-chat-id`}
          type="number"
          step="1"
          class={['s-input mono tabular-nums', { 'is-invalid': Boolean(fieldErrors.chat_id) }]}
          bind:value={draft.chat_id}
          {disabled}
        />
        {#if fieldErrors.chat_id}
          <p class="s-error">{fieldErrors.chat_id}</p>
        {:else}
          <p class="s-hint">支持个人用户 ID 或群组、频道负数 ID。</p>
        {/if}
      </div>
    </div>
  {/if}

  <div class="reuse-row">
    <div class="reuse-copy">
      <span class="s-label">复用消息源机器人凭据</span>
      <p class="s-hint">
        {#if isCreate}
          开启后将自动复用「来源与解析 → Telegram 消息源」中的 Bot Token 与 API 地址，即使关闭长轮询也可发送推送。
        {:else if draft.use_source_bot}
          当前复用「Telegram 消息源」凭据（{sourceTelegramBotConfigured
            ? 'Bot Token 已配置'
            : 'Bot Token 待配置'}）；关闭长轮询时仍可发送通知。
        {:else}
          当前使用此渠道独立配置的 Bot Token 与接口地址。
        {/if}
      </p>
    </div>
    <label class="bb-switch" for={`${idPrefix}-use-source`} title="复用消息源机器人凭据">
      <input
        id={`${idPrefix}-use-source`}
        type="checkbox"
        class="bb-switch-input"
        aria-label="复用消息源机器人凭据"
        bind:checked={draft.use_source_bot}
        {disabled}
      />
      <span class="bb-switch-track" aria-hidden="true">
        <span class="bb-switch-thumb"></span>
      </span>
    </label>
  </div>

  {#if isCreate}
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-chat-id`}>目标 Chat ID</label>
      <input
        id={`${idPrefix}-chat-id`}
        type="number"
        step="1"
        class={['s-input mono tabular-nums', { 'is-invalid': Boolean(fieldErrors.chat_id) }]}
        bind:value={draft.chat_id}
        {disabled}
      />
      {#if fieldErrors.chat_id}
        <p class="s-error">{fieldErrors.chat_id}</p>
      {:else}
        <p class="s-hint">
          {draft.use_source_bot
            ? '填 0 将默认发送给消息源中的操作者 User ID；也可填写群组或频道负数 ID。'
            : '填写接收通知的用户 ID，或群组、频道的负数 ID。'}
        </p>
      {/if}
    </div>
  {/if}

  {#if !draft.use_source_bot}
    <SecretField
      id={`${idPrefix}-bot-token`}
      label="独立 Bot Token"
      field={draft.bot_token}
      error={fieldErrors.bot_token}
      {disabled}
      onchange={(next: SecretFieldState) => (draft.bot_token = next)}
    />

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-api-url`}>自定义 Bot API 地址</label>
      <input
        id={`${idPrefix}-api-url`}
        type="url"
        class={['s-input mono', { 'is-invalid': Boolean(fieldErrors.api_url) }]}
        bind:value={draft.api_url}
        {disabled}
        placeholder="https://api.telegram.org"
      />
      {#if fieldErrors.api_url}
        <p class="s-error">{fieldErrors.api_url}</p>
      {/if}
    </div>
  {/if}
{:else}
  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-name`}>渠道名称</label>
      <input
        id={`${idPrefix}-name`}
        type="text"
        class={['s-input', { 'is-invalid': Boolean(fieldErrors.name) }]}
        bind:value={draft.name}
        {disabled}
        placeholder="ntfy 通知"
        oninput={() => onNameInput?.()}
      />
    </div>

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-topic`}>目标主题</label>
      <input
        id={`${idPrefix}-topic`}
        type="text"
        class={['s-input mono', { 'is-invalid': Boolean(fieldErrors.topic) }]}
        bind:value={draft.topic}
        {disabled}
        placeholder="bigbrother-alerts"
      />
      {#if fieldErrors.topic}
        <p class="s-error">{fieldErrors.topic}</p>
      {:else}
        <p class="s-hint">不能包含空白字符或 /、?、# 分隔符。</p>
      {/if}
    </div>
  </div>

  <div class="s-field">
    <label class="s-label" for={`${idPrefix}-server-url`}>服务地址</label>
    <input
      id={`${idPrefix}-server-url`}
      type="url"
      class={['s-input mono', { 'is-invalid': Boolean(fieldErrors.server_url) }]}
      bind:value={draft.server_url}
      {disabled}
      placeholder={DEFAULT_NTFY_SERVER_URL}
    />
    {#if fieldErrors.server_url}
      <p class="s-error">{fieldErrors.server_url}</p>
    {:else}
      <p class="s-hint">留空默认使用 https://ntfy.sh；自建服务支持子路径，例如 https://example.com/ntfy。</p>
    {/if}
  </div>

  <div class="s-field">
    <span class="s-label" id={`${idPrefix}-auth-label`}>鉴权方式</span>
    <div
      class="auth-mode-group"
      role="radiogroup"
      aria-labelledby={`${idPrefix}-auth-label`}
    >
      {#each AUTH_MODES as option (option.value)}
        <button
          type="button"
          role="radio"
          aria-checked={draft.auth_mode === option.value}
          class={['auth-mode-btn', { 'is-active': draft.auth_mode === option.value }]}
          {disabled}
          onclick={() => (draft.auth_mode = option.value)}
        >
          {option.label}
        </button>
      {/each}
    </div>
    <p class="s-hint">切换鉴权方式并保存后，将自动清除原先未使用的凭据。</p>
  </div>

  {#if draft.auth_mode === 'token'}
    <SecretField
      id={`${idPrefix}-token`}
      label="Access Token"
      kind="secret"
      field={draft.token}
      error={fieldErrors.token}
      {disabled}
      onchange={(next: SecretFieldState) => (draft.token = next)}
    />
  {:else if draft.auth_mode === 'basic'}
    <div class="s-row-2">
      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-username`}>用户名</label>
        <input
          id={`${idPrefix}-username`}
          type="text"
          autocomplete="off"
          class={['s-input', { 'is-invalid': Boolean(fieldErrors.username) }]}
          bind:value={draft.username}
          {disabled}
          placeholder="请输入用户名"
        />
        {#if fieldErrors.username}
          <p class="s-error">{fieldErrors.username}</p>
        {/if}
      </div>

      <SecretField
        id={`${idPrefix}-password`}
        label="密码"
        kind="password"
        field={draft.password}
        error={fieldErrors.password}
        {disabled}
        onchange={(next: SecretFieldState) => (draft.password = next)}
      />
    </div>
  {/if}

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-title`}>默认标题</label>
      <input
        id={`${idPrefix}-title`}
        type="text"
        class="s-input"
        bind:value={draft.title}
        {disabled}
        placeholder={DEFAULT_NTFY_TITLE}
      />
      <p class="s-hint">留空时默认使用 BigBrother。</p>
    </div>

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-priority`}>推送优先级</label>
      <select
        id={`${idPrefix}-priority`}
        class={['s-input', { 'is-invalid': Boolean(fieldErrors.priority) }]}
        value={draft.priority}
        {disabled}
        onchange={(event) => {
          draft.priority = (event.currentTarget as HTMLSelectElement).value;
        }}
      >
        <option value="1">1 · 最低</option>
        <option value="2">2 · 低</option>
        <option value="3">3 · 默认</option>
        <option value="4">4 · 高</option>
        <option value="5">5 · 紧急</option>
      </select>
      {#if fieldErrors.priority}
        <p class="s-error">{fieldErrors.priority}</p>
      {/if}
    </div>
  </div>

  <div class="s-field">
    <label class="s-label" for={`${idPrefix}-tags`}>默认标签</label>
    <input
      id={`${idPrefix}-tags`}
      type="text"
      class="s-input"
      bind:value={draft.tags_input}
      {disabled}
      placeholder="例如：media, done"
    />
    <p class="s-hint">多个标签用逗号分隔，留空则不附带标签。</p>
  </div>
{/if}

<style>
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

  .auth-mode-group {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .auth-mode-btn {
    min-height: 34px;
    padding: 0 12px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-line-strong);
    background: var(--color-bb-input);
    color: var(--color-bb-ink-secondary);
    font-size: 12.5px;
    font-weight: 550;
    cursor: pointer;
    transition: border-color 0.15s ease, background-color 0.15s ease, color 0.15s ease;
  }

  .auth-mode-btn:hover:not(:disabled) {
    border-color: var(--color-bb-mark);
    color: var(--color-bb-ink-strong);
  }

  .auth-mode-btn.is-active {
    border-color: var(--color-bb-mark);
    background: var(--color-bb-mark-soft);
    color: var(--color-bb-ink-strong);
  }

  .auth-mode-btn:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }
</style>
