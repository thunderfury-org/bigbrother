<script lang="ts">
  import type { Snippet } from 'svelte';
  import { AlertDialog } from 'bits-ui';
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import LoaderCircle from '@lucide/svelte/icons/loader-circle';

  interface Props {
    open: boolean;
    title: string;
    description?: string;
    confirmLabel?: string;
    cancelLabel?: string;
    tone?: 'danger' | 'primary';
    loading?: boolean;
    onConfirm: () => void | Promise<void>;
    onCancel?: () => void;
    children?: Snippet;
  }

  let {
    open = $bindable(false),
    title,
    description = '',
    confirmLabel = '确认',
    cancelLabel = '取消',
    tone = 'danger',
    loading = false,
    onConfirm,
    onCancel,
    children,
  }: Props = $props();

  function handleOpenChange(next: boolean) {
    if (!next && loading) return;
    open = next;
    if (!next) {
      onCancel?.();
    }
  }
</script>

<AlertDialog.Root {open} onOpenChange={handleOpenChange}>
  <AlertDialog.Portal>
    <AlertDialog.Overlay class="ui-dialog-overlay" />
    <AlertDialog.Content class="ui-dialog-content">
      <div class="ui-dialog-head">
        {#if tone === 'danger'}
          <span class="ui-dialog-icon is-danger" aria-hidden="true">
            <AlertTriangle size={18} />
          </span>
        {/if}
        <div class="ui-dialog-title-group">
          <AlertDialog.Title class="ui-dialog-title">{title}</AlertDialog.Title>
          {#if description}
            <AlertDialog.Description class="ui-dialog-desc">{description}</AlertDialog.Description>
          {/if}
        </div>
      </div>

      {#if children}
        <div class="ui-dialog-body">
          {@render children()}
        </div>
      {/if}

      <div class="ui-dialog-footer">
        <AlertDialog.Cancel
          type="button"
          class="btn btn-ghost"
          disabled={loading}
          onclick={() => onCancel?.()}
        >
          {cancelLabel}
        </AlertDialog.Cancel>
        <button
          type="button"
          class={tone === 'danger' ? 'btn btn-danger' : 'btn btn-primary'}
          disabled={loading}
          onclick={() => void onConfirm()}
        >
          {#if loading}
            <LoaderCircle size={14} class="animate-spin" />
          {/if}
          <span>{confirmLabel}</span>
        </button>
      </div>
    </AlertDialog.Content>
  </AlertDialog.Portal>
</AlertDialog.Root>
