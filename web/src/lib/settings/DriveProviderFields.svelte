<script lang="ts">
  import type { DriveProviderKind } from '../api';
  import SecretField from '../SecretField.svelte';
  import {
    DEFAULT_AUTH_SERVER_BASE_URL,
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
    onProviderChange,
    onIdInput,
    onNameInput,
  }: Props = $props();
</script>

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
        <p class="s-hint">唯一标识（支持字母、数字、下划线与连字符），创建后不可修改。</p>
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
      <p class="s-hint">数值越大优先级越高，多网盘重复影片默认保留最高优先级来源。</p>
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
    {:else}
      <p class="s-hint">以 / 开头的网盘媒体根目录路径。</p>
    {/if}
  </div>

  <div class="s-field enable-cell">
    <label class="s-checkbox">
      <input type="checkbox" bind:checked={draft.enabled} {disabled} />
      <span>启用该网盘</span>
    </label>
    <p class="s-hint">停用后不参与本地库扫描与默认入库路由。</p>
  </div>
</div>

{#if draft.provider === 'pan123'}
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

  <SecretField
    id={`${idPrefix}-password`}
    label="密码"
    kind="password"
    field={draft.password}
    error={fieldErrors.password}
    {disabled}
    hint="密码严格只写不回显；仅修改其他项时留空即可保持原密码。"
    onchange={(next: SecretFieldState) => (draft.password = next)}
  />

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
{:else if draft.provider === 'pan115'}
  <div class="provider-guide">
    <p class="provider-guide-copy">
      115 网盘直连官方开放平台与网页会话接口。已保存网盘后可直接使用卡片上方的「扫码授权」一键获取
      <strong>Cookie</strong> 与 <strong>Refresh Token</strong>，也可在下方手动填写。
    </p>
  </div>

  <div class="s-field">
    <label class="s-label" for={`${idPrefix}-client-id`}>Client ID</label>
    <input
      id={`${idPrefix}-client-id`}
      type="text"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.client_id)}
      bind:value={draft.client_id}
      {disabled}
      placeholder="留空则使用默认 115 应用 ID (100197303)"
    />
    {#if fieldErrors.client_id}
      <p class="s-error">{fieldErrors.client_id}</p>
    {:else}
      <p class="s-hint">可选；使用自定义 115 开放平台应用时填写，留空将使用内置默认 ID。</p>
    {/if}
  </div>

  <SecretField
    id={`${idPrefix}-cookie`}
    label="Cookie"
    kind="secret"
    field={draft.cookie}
    error={fieldErrors.cookie}
    {disabled}
    hint="用于将 115 分享链接转存到媒体库（扫码授权可自动获取）；留空保持不变。"
    onchange={(next: SecretFieldState) => (draft.cookie = next)}
  />

  <SecretField
    id={`${idPrefix}-refresh-token`}
    label="Refresh Token"
    kind="secret"
    field={draft.refresh_token}
    error={fieldErrors.refresh_token}
    {disabled}
    hint="用于扫描 115 媒体目录并生成播放直链；严格只写不回显，留空保持不变。"
    onchange={(next: SecretFieldState) => (draft.refresh_token = next)}
  />
{:else}
  <!-- Interim ADR-0006 (#222): Quark LibraryGateway/DriveAuthSession adapter lands in #222. -->
  <div class="provider-guide">
    <p class="provider-guide-copy">
      夸克网盘目前仅支持保存配置与 Cookie；远端目录扫描、分享转存与播放直链将在后续适配完成后开放。
    </p>
  </div>

  <SecretField
    id={`${idPrefix}-cookie`}
    label="夸克 Cookie"
    kind="secret"
    field={draft.cookie}
    error={fieldErrors.cookie}
    {disabled}
    hint="严格只写不回显；仅修改其他项时留空即可保持原值。"
    onchange={(next: SecretFieldState) => (draft.cookie = next)}
  />
{/if}

<style>
  .enable-cell {
    justify-content: flex-end;
    padding-top: 6px;
  }

  .provider-guide {
    padding: 11px 13px;
    border-radius: 8px;
    border: 1px solid rgba(56, 189, 248, 0.24);
    background: rgba(56, 189, 248, 0.06);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .provider-guide-copy {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: #cbd5e1;
  }
</style>
