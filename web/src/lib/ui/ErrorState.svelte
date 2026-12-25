<script lang="ts">
  import AlertCircle from '@lucide/svelte/icons/alert-circle';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';

  interface Props {
    title?: string;
    message: string;
    retryLabel?: string;
    retrying?: boolean;
    compact?: boolean;
    onRetry?: () => void | Promise<void>;
  }

  let {
    title = '加载失败',
    message,
    retryLabel = '重新加载',
    retrying = false,
    compact = false,
    onRetry,
  }: Props = $props();
</script>

<div class={['ui-error-state', { "is-compact": compact }]} role="alert">
  <div class="ui-error-icon" aria-hidden="true">
    <AlertCircle size={compact ? 18 : 22} />
  </div>
  <h3 class="ui-error-title">{title}</h3>
  <p class="ui-error-desc">{message}</p>
  {#if onRetry}
    <div class="ui-error-actions">
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={retrying}
        onclick={() => void onRetry()}
      >
        <RotateCw size={14} class={retrying ? 'animate-spin' : ''} />
        <span>{retrying ? '重试中…' : retryLabel}</span>
      </button>
    </div>
  {/if}
</div>
