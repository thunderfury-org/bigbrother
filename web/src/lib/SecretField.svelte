<script lang="ts">
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Undo2 from '@lucide/svelte/icons/undo-2';
  import {
    cancelSecretClear,
    markSecretClear,
    secretPlaceholder,
    secretStatusSummary,
    setSecretInput,
    type SecretFieldState,
    type SecretKind,
  } from './settingsState';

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

  const summary = $derived(secretStatusSummary(field, kind));
  const placeholder = $derived(secretPlaceholder(field, kind));
  const canClear = $derived(
    !field.pendingClear && (field.status.configured || field.input.length > 0),
  );
  const badgeClass = $derived(
    field.pendingClear
      ? 'secret-badge is-clear'
      : field.input.length > 0
        ? 'secret-badge is-pending'
        : field.status.configured
          ? 'secret-badge is-configured'
          : 'secret-badge is-empty',
  );
</script>

<div class="field">
  <div class="secret-head">
    <label class="field-label" for={id}>{label}</label>
    <span class={badgeClass}>{summary}</span>
  </div>
  <div class="secret-row">
    <input
      {id}
      type="password"
      autocomplete="new-password"
      class="input secret-input"
      class:is-invalid={Boolean(error)}
      value={field.input}
      {placeholder}
      {disabled}
      oninput={(e) => onchange(setSecretInput(field, e.currentTarget.value))}
    />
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
    <p class="field-error">{error}</p>
  {:else if hint}
    <p class="field-hint">{hint}</p>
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
    font-size: 11px;
    font-weight: 600;
    font-family: var(--font-mono);
    padding: 1px 7px;
    border-radius: 4px;
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
    background: rgba(255, 255, 255, 0.04);
  }

  .secret-badge.is-configured {
    color: #34d399;
    background: rgba(16, 185, 129, 0.1);
    border-color: rgba(16, 185, 129, 0.25);
  }

  .secret-badge.is-pending {
    color: #fbbf24;
    background: rgba(245, 158, 11, 0.12);
    border-color: rgba(245, 158, 11, 0.28);
  }

  .secret-badge.is-clear {
    color: #fb7185;
    background: rgba(244, 63, 94, 0.12);
    border-color: rgba(244, 63, 94, 0.28);
  }

  .secret-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .secret-input {
    flex: 1;
    min-width: 0;
  }

  .secret-input.is-invalid {
    border-color: rgba(244, 63, 94, 0.65);
  }

  .field-hint {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .field-error {
    margin: 2px 0 0;
    font-size: 12px;
    color: #fb7185;
  }
</style>
