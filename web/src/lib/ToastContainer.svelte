<script lang="ts">
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import AlertCircle from '@lucide/svelte/icons/alert-circle';
  import Info from '@lucide/svelte/icons/info';
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import X from '@lucide/svelte/icons/x';
  import { toasts } from './toast.svelte';
</script>

<div class="toast-container" aria-live="polite" aria-atomic="true">
  {#each toasts.items as item (item.id)}
    <div class="toast toast-{item.type}" role="alert">
      <div class="toast-icon">
        {#if item.type === 'success'}
          <CheckCircle2 size={16} />
        {:else if item.type === 'error'}
          <AlertCircle size={16} />
        {:else if item.type === 'warning'}
          <AlertTriangle size={16} />
        {:else}
          <Info size={16} />
        {/if}
      </div>
      <div class="toast-message">{item.message}</div>
      <button
        type="button"
        class="toast-close"
        onclick={() => toasts.dismiss(item.id)}
        aria-label="关闭通知"
      >
        <X size={14} />
      </button>
    </div>
  {/each}
</div>

<style>
  .toast-container {
    position: fixed;
    bottom: 24px;
    right: 24px;
    z-index: 9999;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: calc(100vw - 32px);
    width: 380px;
    pointer-events: none;
  }

  .toast {
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 14px;
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-line);
    border-radius: 10px;
    box-shadow: var(--shadow-popover);
    color: var(--color-bb-ink);
    font-size: 13px;
    font-weight: 500;
    animation: toast-slide 0.2s cubic-bezier(0.16, 1, 0.3, 1);
  }

  .toast-success {
    border-color: var(--color-bb-ok-border);
  }

  .toast-success .toast-icon {
    color: var(--color-bb-ok);
  }

  .toast-error {
    border-color: var(--color-bb-danger-border);
  }

  .toast-error .toast-icon {
    color: var(--color-bb-danger);
  }

  .toast-warning {
    border-color: var(--color-bb-run-border);
  }

  .toast-warning .toast-icon {
    color: var(--color-bb-run);
  }

  .toast-info {
    border-color: var(--color-bb-info-border);
  }

  .toast-info .toast-icon {
    color: var(--color-bb-info);
  }

  .toast-icon {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .toast-message {
    flex: 1;
    min-width: 0;
    line-height: 1.45;
    word-break: break-word;
  }

  .toast-close {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border-radius: 5px;
    border: none;
    background: transparent;
    color: var(--color-bb-muted);
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .toast-close:hover {
    color: var(--color-bb-ink-strong);
    background: var(--color-bb-surface-subtle);
  }

  @keyframes toast-slide {
    from {
      opacity: 0;
      transform: translateY(10px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  @media (max-width: 640px) {
    .toast-container {
      bottom: 16px;
      right: 16px;
      left: 16px;
      width: auto;
    }
  }
</style>
