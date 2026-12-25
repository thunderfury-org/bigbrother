<script lang="ts">
  import type { Component } from 'svelte';
  import Skeleton from './Skeleton.svelte';
  import ErrorState from './ui/ErrorState.svelte';

  interface Props {
    loader: () => Promise<{ default: Component }>;
  }

  let { loader }: Props = $props();
  let componentPromise = $state.raw<Promise<{ default: Component }> | null>(null);

  function load() {
    componentPromise = loader();
  }

  $effect(() => {
    load();
  });
</script>

{#if componentPromise}
  {#await componentPromise}
    <div class="lazy-route-fallback" aria-busy="true">
      <Skeleton width="12rem" height="1.75rem" />
      <Skeleton width="100%" height="12rem" />
    </div>
  {:then mod}
    <mod.default />
  {:catch err}
    <ErrorState
      title="页面加载失败"
      message={err instanceof Error ? err.message : String(err)}
      onRetry={load}
    />
  {/await}
{/if}

<style>
  .lazy-route-fallback {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
</style>
