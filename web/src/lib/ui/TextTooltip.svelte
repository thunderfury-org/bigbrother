<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Tooltip } from 'bits-ui';

  interface Props {
    text: string | null | undefined;
    side?: 'top' | 'bottom' | 'left' | 'right';
    class?: string;
    children: Snippet;
  }

  let {
    text,
    side = 'top',
    class: className = '',
    children,
  }: Props = $props();

  const trimmed = $derived(text?.trim() ?? '');
</script>

{#if trimmed}
  <Tooltip.Provider delayDuration={250}>
    <Tooltip.Root>
      <Tooltip.Trigger class={`ui-tooltip-trigger ${className}`}>
        {@render children()}
      </Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content class="ui-tooltip-content" {side} sideOffset={6}>
          {trimmed}
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  </Tooltip.Provider>
{:else}
  <span class={className}>
    {@render children()}
  </span>
{/if}
