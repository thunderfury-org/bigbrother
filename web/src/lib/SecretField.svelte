<script lang="ts">
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Undo2 from '@lucide/svelte/icons/undo-2';
  import {
    cancelSecretClear,
    markSecretClear,
    secretPlaceholder,
    secretStatusBadgeParts,
    setSecretInput,
    type SecretFieldState,
    type SecretKind,
  } from './settingsState';
  import './settings/settings.css';

  interface Props {
    id: string;
    label: string;
    kind?: SecretKind;
    field: SecretFieldState;
    error?: string;
    hint?: string;
    disabled?: boolean;
    onchange: (next: SecretFieldState) => void;
  }

  let {
    id,
    label,
    kind = 'secret',
    field,
    error = '',
    hint = '',
    disabled = false,
    onchange,
  }: Props = $props();

  let showDraft = $state(false);

  $effect(() => {
    if (field.input.length === 0 || field.pendingClear) {
      showDraft = false;
    }
  });

  const badge = $derived(secretStatusBadgeParts(field, kind));
  const placeholder = $derived(secretPlaceholder(field, kind));
  const canClear = $derived(
    !field.pendingClear && (field.status.configured || field.input.length > 0),
  );
  const canRevealDraft = $derived(field.input.length > 0 && !field.pendingClear);
</script>

<div class="s-field">
  <div class="secret-head">
    <label class="s-label" for={id}>{label}</label>
    <span
      class="secret-badge"
      class:is-configured={badge.tone === 'configured'}
      class:is-pending={badge.tone === 'pending'}
      class:is-clear={badge.tone === 'clear'}
      class:is-empty={badge.tone === 'empty'}
    >
      <span>{badge.label}</span>
      {#if badge.preview}
        <span class="mono tabular-nums secret-preview">{badge.preview}</span>
      {/if}
    </span>
  </div>

  <div class="secret-row">
    <div class="secret-input-wrap">
      <input
        {id}
        type={canRevealDraft && showDraft ? 'text' : 'password'}
        autocomplete="new-password"
        class="s-input secret-input"
        class:has-eye={canRevealDraft}
        class:is-invalid={Boolean(error)}
        value={field.input}
        {placeholder}
        {disabled}
        oninput={(e) => onchange(setSecretInput(field, e.currentTarget.value))}
      />
      {#if canRevealDraft}
        <button
          type="button"
          class="secret-eye-btn"
          {disabled}
          aria-label={showDraft ? '隐藏输入内容' : '显示输入内容'}
          title={showDraft ? '隐藏输入内容' : '显示输入内容'}
          onclick={() => (showDraft = !showDraft)}
        >
          {#if showDraft}
            <EyeOff size={15} />
          {:else}
            <Eye size={15} />
          {/if}
        </button>
      {/if}
    </div>

    {#if field.pendingClear}
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        {disabled}
        onclick={() => onchange(cancelSecretClear(field))}
      >
        <Undo2 size={14} />
        <span>撤销清除</span>
      </button>
    {:else if canClear}
      <button
        type="button"
        class="btn btn-danger-ghost btn-sm"
        {disabled}
        onclick={() => onchange(markSecretClear(field))}
      >
        <Trash2 size={14} />
        <span>清除</span>
      </button>
    {/if}
  </div>

  {#if error}
    <p class="s-error">{error}</p>
  {:else if hint}
    <p class="s-hint">{hint}</p>
  {/if}
</div>

<style>
  .secret-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .secret-badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    font-weight: 600;
    padding: 2px 8px;
    border-radius: 5px;
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
    background: rgba(255, 255, 255, 0.04);
  }

  .secret-badge.is-configured {
    color: #34d399;
    background: rgba(16, 185, 129, 0.1);
    border-color: rgba(16, 185, 129, 0.24);
  }

  .secret-badge.is-pending {
    color: #fbbf24;
    background: rgba(245, 158, 11, 0.11);
    border-color: rgba(245, 158, 11, 0.28);
  }

  .secret-badge.is-clear {
    color: #fb7185;
    background: rgba(244, 63, 94, 0.11);
    border-color: rgba(244, 63, 94, 0.28);
  }

  .secret-preview {
    font-size: 11px;
    opacity: 0.9;
  }

  .secret-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .secret-input-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
  }

  .secret-input.has-eye {
    padding-right: 36px;
  }

  .secret-eye-btn {
    position: absolute;
    right: 6px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--color-bb-muted);
    cursor: pointer;
    transition: color 0.15s ease, background-color 0.15s ease;
  }

  .secret-eye-btn:hover:not(:disabled) {
    color: #ffffff;
    background: rgba(255, 255, 255, 0.08);
  }

  .secret-eye-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
</style>
