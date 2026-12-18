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

  // bits-ui targets a <button> and merges `type` / `tabindex` into the trigger props.
  // Neither belongs on the span we render instead.
  function spanTriggerProps(props: Record<string, unknown>) {
    const rest = { ...props };
    delete rest.type;
    delete rest.tabindex;
    return rest;
  }
</script>

{#if trimmed}
  <Tooltip.Provider delayDuration={250}>
    <Tooltip.Root>
      <!--
        Render the trigger as a plain span instead of bits-ui's default <button>. Callers place
        tooltips inside buttons and links, where a nested button would be invalid HTML and
        would add button chrome around every label. `type` and `tabindex` are dropped so the
        span neither looks like nor behaves like a focusable control.
      -->
      <Tooltip.Trigger class={`ui-tooltip-trigger ${className}`}>
        {#snippet child({ props })}
          <span {...spanTriggerProps(props)}>
            {@render children()}
          </span>
        {/snippet}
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
