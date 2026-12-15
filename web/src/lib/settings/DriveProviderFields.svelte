<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link';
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

  const authOrigin = $derived.by(() => {
    const raw = draft.auth_server_base_url.trim() || DEFAULT_AUTH_SERVER_BASE_URL;
    try {
      const parsed = new URL(raw);
      if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
        return parsed.origin;
      }
    } catch {
      // ignore invalid partial URL
    }
    return null;
  });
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
      115 媒体库通过 OpenList 开放接口访问。请先获取 <strong>Client ID</strong> 与
      <strong>Refresh Token</strong>，并保持下方鉴权服务地址与授权工具一致。
    </p>
    <div class="provider-guide-links">
      <a
        href="https://doc.oplist.org/guide/drivers/115"
        target="_blank"
        rel="noopener noreferrer"
        class="guide-link"
      >
        <span>OpenList 115 授权指引</span>
        <ExternalLink size={12} />
      </a>
      {#if authOrigin}
        <a
          href={authOrigin}
          target="_blank"
          rel="noopener noreferrer"
          class="guide-link mono"
        >
          <span>{authOrigin}</span>
          <ExternalLink size={12} />
        </a>
      {/if}
    </div>
  </div>

  <div class="s-field">
    <label class="s-label" for={`${idPrefix}-auth-url`}>OpenList 鉴权服务地址</label>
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

  <div class="s-field">
    <label class="s-label" for={`${idPrefix}-client-id`}>Client ID</label>
    <input
      id={`${idPrefix}-client-id`}
      type="text"
      class="s-input mono"
      class:is-invalid={Boolean(fieldErrors.client_id)}
      bind:value={draft.client_id}
      {disabled}
      placeholder="OpenList 115 应用 ID"
    />
    {#if fieldErrors.client_id}
      <p class="s-error">{fieldErrors.client_id}</p>
    {/if}
  </div>

  <SecretField
    id={`${idPrefix}-refresh-token`}
    label="Refresh Token"
    kind="secret"
    field={draft.refresh_token}
    error={fieldErrors.refresh_token}
    {disabled}
    hint="刷新令牌严格只写不回显；留空保持不变。"
    onchange={(next: SecretFieldState) => (draft.refresh_token = next)}
  />
{:else}
  <SecretField
    id={`${idPrefix}-cookie`}
    label="夸克 Cookie"
    kind="secret"
    field={draft.cookie}
    error={fieldErrors.cookie}
    {disabled}
    hint="用于扫描夸克网盘媒体库并生成播放直链；严格只写不回显，留空保持不变。"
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

  .provider-guide-links {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px 14px;
  }

  .guide-link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    color: #38bdf8;
    text-decoration: none;
  }

  .guide-link:hover {
    text-decoration: underline;
  }
</style>
