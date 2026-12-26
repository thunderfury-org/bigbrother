<script lang="ts">
  import type { Snippet } from 'svelte';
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
    extraActions?: Snippet;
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
    extraActions,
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
      class={['secret-badge', { "is-configured": badge.tone === 'configured', "is-pending": badge.tone === 'pending', "is-clear": badge.tone === 'clear', "is-empty": badge.tone === 'empty' }]}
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
        class={['s-input secret-input', { "has-eye": canRevealDraft, "is-invalid": Boolean(error) }]}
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

    {#if extraActions}
      {@render extraActions()}
    {/if}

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
    background: var(--color-bb-surface-subtle);
  }

  .secret-badge.is-configured {
    color: var(--color-bb-ok-text);
    background: var(--color-bb-ok-soft);
    border-color: var(--color-bb-ok-border);
  }

  .secret-badge.is-pending {
    color: var(--color-bb-run-text);
    background: var(--color-bb-run-soft);
    border-color: var(--color-bb-run-border);
  }

  .secret-badge.is-clear {
    color: var(--color-bb-danger-text);
    background: var(--color-bb-danger-soft);
    border-color: var(--color-bb-danger-border);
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
    color: var(--color-bb-ink-strong);
    background: var(--color-bb-surface-subtle);
  }

  .secret-eye-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  @media (max-width: 480px) {
    .secret-row {
      flex-wrap: wrap;
    }

    .secret-input-wrap {
      flex: 1 1 100%;
    }
  }
</style>
