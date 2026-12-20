<script lang="ts">
  import type { DriveProviderKind } from '../api';
  import SecretField from '../SecretField.svelte';
  import {
    DEFAULT_AUTH_SERVER_BASE_URL,
    DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL,
    type DriveDraft,
    type SecretFieldState,
  } from '../settingsState';
  import './settings.css';

  interface Props {
    draft: DriveDraft;
    fieldErrors: Record<string, string>;
    disabled?: boolean;
    idPrefix: string;
    isCreate?: boolean;
    section?: 'all' | 'routing' | 'credentials';
    onProviderChange?: (provider: DriveProviderKind) => void;
    onIdInput?: () => void;
    onNameInput?: () => void;
  }

  let {
    draft = $bindable(),
    fieldErrors,
    disabled = false,
    idPrefix,
    isCreate = false,
    section = 'all',
    onProviderChange,
    onIdInput,
    onNameInput,
  }: Props = $props();

  const showRouting = $derived(section === 'all' || section === 'routing');
  const showCredentials = $derived(section === 'all' || section === 'credentials');
</script>

{#if showRouting}
  {#if isCreate}
    <div class="s-row-2">
      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-provider`}>网盘类型</label>
        <select
          id={`${idPrefix}-provider`}
          class="s-input"
          value={draft.provider}
          {disabled}
          onchange={(event) => {
            const next = (event.currentTarget as HTMLSelectElement).value as DriveProviderKind;
            if (onProviderChange) {
              onProviderChange(next);
            } else {
              draft.provider = next;
            }
          }}
        >
          <option value="pan123">123 云盘</option>
          <option value="pan115">115 网盘</option>
          <option value="quark">夸克网盘</option>
        </select>
        {#if fieldErrors.provider}
          <p class="s-error">{fieldErrors.provider}</p>
        {/if}
      </div>

      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-id`}>网盘 ID</label>
        <input
          id={`${idPrefix}-id`}
          type="text"
          class="s-input mono"
          class:is-invalid={Boolean(fieldErrors.id)}
          bind:value={draft.drive_id}
          {disabled}
          placeholder="pan123-main"
          oninput={() => onIdInput?.()}
        />
        {#if fieldErrors.id}
          <p class="s-error">{fieldErrors.id}</p>
        {:else}
          <p class="s-hint">唯一标识，创建后不可修改。</p>
        {/if}
      </div>
    </div>
  {/if}

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-name`}>显示名称</label>
      <input
        id={`${idPrefix}-name`}
        type="text"
        class="s-input"
        class:is-invalid={Boolean(fieldErrors.name)}
        bind:value={draft.name}
        {disabled}
        placeholder="例如：主 123 云盘"
        oninput={() => onNameInput?.()}
      />
      {#if fieldErrors.name}
        <p class="s-error">{fieldErrors.name}</p>
      {/if}
    </div>

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-priority`}>优先级</label>
      <input
        id={`${idPrefix}-priority`}
        type="number"
        class="s-input mono tabular-nums"
        class:is-invalid={Boolean(fieldErrors.priority)}
        bind:value={draft.priority}
        {disabled}
      />
      {#if fieldErrors.priority}
        <p class="s-error">{fieldErrors.priority}</p>
      {:else}
        <p class="s-hint">数值越大优先级越高，重复媒体保留高优先级来源。</p>
      {/if}
    </div>
  </div>

  <div class="s-row-2">
    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-remote-path`}>远端目录路径</label>
      <input
        id={`${idPrefix}-remote-path`}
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

    <div class="s-field enable-cell">
      <label class="s-checkbox">
        <input type="checkbox" bind:checked={draft.enabled} {disabled} />
        <span>启用该网盘</span>
      </label>
      <p class="s-hint">停用后不参与扫描与默认入库。</p>
    </div>
  </div>
{/if}

{#if showCredentials}
  {#if draft.provider === 'pan123'}
    <div class="s-row-2">
      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-username`}>账号</label>
        <input
          id={`${idPrefix}-username`}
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

      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-auth-url`}>鉴权服务地址</label>
        <input
          id={`${idPrefix}-auth-url`}
          type="url"
          class="s-input mono"
          class:is-invalid={Boolean(fieldErrors.auth_server_base_url)}
          bind:value={draft.auth_server_base_url}
          {disabled}
          placeholder={DEFAULT_AUTH_SERVER_BASE_URL}
        />
        {#if fieldErrors.auth_server_base_url}
          <p class="s-error">{fieldErrors.auth_server_base_url}</p>
        {/if}
      </div>
    </div>

    <SecretField
      id={`${idPrefix}-password`}
      label="密码"
      kind="password"
      field={draft.password}
      error={fieldErrors.password}
      {disabled}
      hint="仅写不回显；留空保持不变。"
      onchange={(next: SecretFieldState) => (draft.password = next)}
    />
  {:else if draft.provider === 'pan115'}
    {#if isCreate}
      <div class="provider-guide">
        <p class="provider-guide-copy">
          创建后可直接使用「扫码授权」自动获取 <strong>Cookie</strong> 与 <strong>Refresh Token</strong>，也可现在手动填写。
        </p>
      </div>
    {/if}

    <div class="s-field">
      <label class="s-label" for={`${idPrefix}-client-id`}>Client ID</label>
      <input
        id={`${idPrefix}-client-id`}
        type="text"
        class="s-input mono"
        class:is-invalid={Boolean(fieldErrors.client_id)}
        bind:value={draft.client_id}
        {disabled}
        placeholder="留空使用默认 115 应用 ID (100197303)"
      />
      {#if fieldErrors.client_id}
        <p class="s-error">{fieldErrors.client_id}</p>
      {/if}
    </div>

    <SecretField
      id={`${idPrefix}-cookie`}
      label="Cookie"
      kind="secret"
      field={draft.cookie}
      error={fieldErrors.cookie}
      {disabled}
      hint="用于 115 分享转存（扫码自动获取）；留空保持不变。"
      onchange={(next: SecretFieldState) => (draft.cookie = next)}
    />

    <SecretField
      id={`${idPrefix}-refresh-token`}
      label="Refresh Token"
      kind="secret"
      field={draft.refresh_token}
      error={fieldErrors.refresh_token}
      {disabled}
      hint="用于扫描媒体目录与生成直链；留空保持不变。"
      onchange={(next: SecretFieldState) => (draft.refresh_token = next)}
    />
  {:else}
    {#if isCreate}
      <div class="provider-guide">
        <p class="provider-guide-copy">
          创建后可通过「扫码授权」完成夸克 TV 授权以启用原画 302 播放，并填写 <strong>网页 Cookie</strong> 以支持同源转存、目录管理与字幕下载。
        </p>
      </div>
    {/if}

    <SecretField
      id={`${idPrefix}-cookie`}
      label="网页 Cookie"
      kind="secret"
      field={draft.cookie}
      error={fieldErrors.cookie}
      {disabled}
      hint="用于目录管理、同源分享转存与字幕下载；留空保持不变。"
      onchange={(next: SecretFieldState) => (draft.cookie = next)}
    />

    <SecretField
      id={`${idPrefix}-refresh-token`}
      label="TV Refresh Token"
      kind="secret"
      field={draft.refresh_token}
      error={fieldErrors.refresh_token}
      {disabled}
      hint="可选；通常通过扫码授权自动获取，用于原画 302 播放；留空保持不变。"
      onchange={(next: SecretFieldState) => (draft.refresh_token = next)}
    />

    <div class="s-row-2">
      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-device-id`}>Device ID</label>
        <input
          id={`${idPrefix}-device-id`}
          type="text"
          class="s-input mono"
          class:is-invalid={Boolean(fieldErrors.device_id)}
          bind:value={draft.device_id}
          {disabled}
          placeholder="留空将在首次授权时自动生成"
        />
        {#if fieldErrors.device_id}
          <p class="s-error">{fieldErrors.device_id}</p>
        {/if}
      </div>

      <div class="s-field">
        <label class="s-label" for={`${idPrefix}-tv-auth-url`}>TV 令牌服务地址</label>
        <input
          id={`${idPrefix}-tv-auth-url`}
          type="text"
          class="s-input mono"
          class:is-invalid={Boolean(fieldErrors.tv_auth_server_base_url)}
          bind:value={draft.tv_auth_server_base_url}
          {disabled}
          placeholder={DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL}
        />
        {#if fieldErrors.tv_auth_server_base_url}
          <p class="s-error">{fieldErrors.tv_auth_server_base_url}</p>
        {/if}
      </div>
    </div>
  {/if}
{/if}

<style>
  .enable-cell {
    justify-content: flex-start;
    padding-top: 26px;
  }

  @media (max-width: 640px) {
    .enable-cell {
      padding-top: 4px;
    }
  }

  .provider-guide {
    padding: 10px 12px;
    border-radius: 7px;
    border: 1px solid rgba(56, 189, 248, 0.24);
    background: rgba(56, 189, 248, 0.06);
  }

  .provider-guide-copy {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-ink-secondary);
  }
</style>
