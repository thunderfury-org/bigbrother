<script lang="ts">
  import type { Component } from 'svelte';
  import { DropdownMenu } from 'bits-ui';
  import MoreHorizontal from '@lucide/svelte/icons/more-horizontal';

  export interface ActionMenuItem {
    id: string;
    label: string;
    icon?: Component<{ size?: number; class?: string }>;
    tone?: 'default' | 'danger';
    disabled?: boolean;
    href?: string;
    external?: boolean;
    onSelect?: () => void;
  }

  interface Props {
    label?: string;
    disabled?: boolean;
    align?: 'start' | 'center' | 'end';
    items: ActionMenuItem[];
  }

  let {
    label = '更多操作',
    disabled = false,
    align = 'end',
    items,
  }: Props = $props();
</script>

<DropdownMenu.Root>
  <DropdownMenu.Trigger
    type="button"
    class="btn btn-ghost btn-sm ui-menu-trigger"
    aria-label={label}
    title={label}
    {disabled}
  >
    <MoreHorizontal size={15} />
  </DropdownMenu.Trigger>
  <DropdownMenu.Portal>
    <DropdownMenu.Content class="ui-menu-content" {align} sideOffset={6}>
      {#each items as item (item.id)}
        {#if item.href}
          <DropdownMenu.Item
            class={item.tone === 'danger' ? 'ui-menu-item is-danger' : 'ui-menu-item'}
            disabled={item.disabled}
            onSelect={() => {
              if (item.external) {
                window.open(item.href, '_blank', 'noopener,noreferrer');
              } else if (item.href) {
                window.location.assign(item.href);
              }
            }}
          >
            {#if item.icon}
              {const Icon = $derived(item.icon)}
              <Icon size={14} />
            {/if}
            <span>{item.label}</span>
          </DropdownMenu.Item>
        {:else}
          <DropdownMenu.Item
            class={item.tone === 'danger' ? 'ui-menu-item is-danger' : 'ui-menu-item'}
            disabled={item.disabled}
            onSelect={() => item.onSelect?.()}
          >
            {#if item.icon}
              {const Icon = $derived(item.icon)}
              <Icon size={14} />
            {/if}
            <span>{item.label}</span>
          </DropdownMenu.Item>
        {/if}
      {/each}
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>
