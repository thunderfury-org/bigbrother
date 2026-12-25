<script lang="ts">
  import type { Component, Snippet } from 'svelte';
  import Inbox from '@lucide/svelte/icons/inbox';

  interface Props {
    title: string;
    description?: string;
    icon?: Component<{ size?: number; class?: string }>;
    actionLabel?: string;
    onAction?: () => void;
    compact?: boolean;
    actions?: Snippet;
  }

  let {
    title,
    description = '',
    icon: Icon = Inbox,
    actionLabel = '',
    onAction,
    compact = false,
    actions,
  }: Props = $props();
</script>

<div class={['ui-empty-state', { "is-compact": compact }]} role="status">
  <div class="ui-empty-icon" aria-hidden="true">
    <Icon size={compact ? 18 : 22} />
  </div>
  <h3 class="ui-empty-title">{title}</h3>
  {#if description}
    <p class="ui-empty-desc">{description}</p>
  {/if}
  {#if actions}
    <div class="ui-empty-actions">
      {@render actions()}
    </div>
  {:else if actionLabel && onAction}
    <div class="ui-empty-actions">
      <button type="button" class="btn btn-primary btn-sm" onclick={onAction}>
        {actionLabel}
      </button>
    </div>
  {/if}
</div>
