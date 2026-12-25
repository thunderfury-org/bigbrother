<script lang="ts">
  import Bell from '@lucide/svelte/icons/bell';
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import Link2 from '@lucide/svelte/icons/link-2';
  import Server from '@lucide/svelte/icons/server';
  import Sparkles from '@lucide/svelte/icons/sparkles';
  import type { ConsoleConfigView } from '../api';
  import {
    SETTINGS_GROUPS,
    type GroupIndicator,
    type SettingsGroupId,
  } from '../settingsState';
  import { copyToClipboard } from '../clipboard';
  import { toasts } from '../toast.svelte';

  interface Props {
    activeGroup: SettingsGroupId;
    configPath: string;
    consoleConfig: ConsoleConfigView;
    indicators: Record<SettingsGroupId, GroupIndicator | null>;
    onSelect: (group: SettingsGroupId) => void;
  }

  let { activeGroup, configPath, consoleConfig, indicators, onSelect }: Props = $props();

  let copied = $state(false);
  let navEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const targetGroup = activeGroup;
    if (!navEl || navEl.scrollWidth <= navEl.clientWidth) return;
    const activeTab = navEl.querySelector<HTMLElement>(`[data-group="${targetGroup}"]`);
    if (!activeTab) return;
    const left =
      activeTab.offsetLeft - Math.max(0, (navEl.clientWidth - activeTab.offsetWidth) / 2);
    navEl.scrollLeft = Math.max(0, left);
  });

  async function copyPath() {
    try {
      await copyToClipboard(configPath);
      copied = true;
      toasts.success('已复制配置文件路径');
      setTimeout(() => {
        copied = false;
      }, 2000);
    } catch {
      toasts.error('复制失败，请手动复制路径');
    }
  }
</script>

<aside class="sidebar" aria-label="设置分组导航">
  <div bind:this={navEl} class="nav-rail" role="tablist" aria-label="系统设置分组">
    {#each SETTINGS_GROUPS as group (group.id)}
      {const active = $derived(activeGroup === group.id)}
      {const indicator = $derived(indicators[group.id])}
      <button
        type="button"
        role="tab"
        data-group={group.id}
        aria-selected={active}
        class={['rail-item', { "is-active": active }]}
        onclick={() => onSelect(group.id)}
      >
        <span class="rail-icon" aria-hidden="true">
          {#if group.id === 'drives'}
            <HardDrive size={16} />
          {:else if group.id === 'sources'}
            <Link2 size={16} />
          {:else if group.id === 'notifications'}
            <Bell size={16} />
          {:else if group.id === 'metadata'}
            <Sparkles size={16} />
          {:else}
            <Server size={16} />
          {/if}
        </span>
        <span class="rail-text">
          <span class="rail-title">{group.label}</span>
          <span class="rail-sub">{group.sublabel}</span>
        </span>
        {#if indicator}
          <span
            class={`rail-dot is-${indicator.tone}`}
            title={indicator.title}
            aria-label={indicator.title}
          ></span>
        {/if}
      </button>
    {/each}
  </div>

  <div class="sidebar-footer">
    <div class="console-compact" aria-label="Web 控制台状态">
      <div class="footer-head">
        <span class="footer-caption">Web 控制台</span>
        <div class="console-pills">
          <span class={['console-state-pill', { "is-enabled": consoleConfig.enable }]}>
            {consoleConfig.enable ? '已启用' : '未启用'}
          </span>
          <span class="console-ro-pill">只读</span>
        </div>
      </div>
      <div class="console-addr mono tabular-nums">
        {consoleConfig.host}:{consoleConfig.port}
      </div>
      <p class="console-compact-hint">
        监听参数需编辑配置文件并重启生效
      </p>
    </div>

    <div class="config-file-compact">
      <div class="footer-head">
        <span class="footer-caption">配置文件</span>
        <button
          type="button"
          class="copy-btn"
          onclick={() => void copyPath()}
          title="复制配置文件路径"
          aria-label="复制配置文件路径"
        >
          {#if copied}
            <Check size={12} />
            <span>已复制</span>
          {:else}
            <Copy size={12} />
            <span>复制</span>
          {/if}
        </button>
      </div>
      <p class="footer-path mono" title={configPath}>{configPath}</p>
    </div>
  </div>
</aside>

<style>
  .sidebar {
    width: 264px;
    position: sticky;
    top: 84px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    flex-shrink: 0;
  }

  .nav-rail {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .rail-item {
    position: relative;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    width: 100%;
    padding: 10px 12px 10px 14px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: transparent;
    color: var(--color-bb-muted);
    text-align: left;
    cursor: pointer;
    transition: background-color 0.15s ease, color 0.15s ease, border-color 0.15s ease;
  }

  .rail-item:hover:not(.is-active) {
    background: var(--color-bb-surface-subtle);
    color: var(--color-bb-ink-strong);
  }

  .rail-item.is-active {
    background: var(--color-bb-surface);
    border-color: var(--color-bb-line);
    color: var(--color-bb-ink-strong);
  }

  .rail-item.is-active::before {
    content: "";
    position: absolute;
    left: 0;
    top: 8px;
    bottom: 8px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--color-bb-mark);
  }

  .rail-icon {
    margin-top: 2px;
    flex-shrink: 0;
    color: inherit;
  }

  .rail-item.is-active .rail-icon {
    color: var(--color-bb-mark);
  }

  .rail-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }

  .rail-title {
    font-size: 13.5px;
    font-weight: 600;
    line-height: 1.35;
    color: inherit;
  }

  .rail-sub {
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--color-bb-subtle);
  }

  .rail-item.is-active .rail-sub {
    color: var(--color-bb-muted);
  }

  .rail-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    margin-top: 6px;
    flex-shrink: 0;
  }

  .rail-dot.is-danger {
    background: var(--color-bb-danger);
  }

  .rail-dot.is-dirty,
  .rail-dot.is-warn {
    background: var(--color-bb-run);
  }

  .sidebar-footer {
    padding: 14px 12px 0;
    border-top: 1px solid var(--color-bb-line);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .console-compact,
  .config-file-compact {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .console-compact {
    padding: 9px 10px;
    border: 1px solid var(--color-bb-line);
    border-radius: 8px;
    background: var(--color-bb-surface-subtle);
  }

  .console-pills {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .console-state-pill,
  .console-ro-pill {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
    color: var(--color-bb-muted);
  }

  .console-state-pill.is-enabled {
    color: var(--color-bb-ok-text);
    background: var(--color-bb-ok-soft);
    border-color: var(--color-bb-ok-border);
  }

  .console-addr {
    font-size: 12px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
    overflow-wrap: anywhere;
  }

  .console-compact-hint {
    margin: 0;
    font-size: 11px;
    line-height: 1.4;
    color: var(--color-bb-subtle);
  }

  .footer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .footer-caption {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--color-bb-muted);
  }

  .copy-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border: 1px solid var(--color-bb-line);
    border-radius: 5px;
    background: var(--color-bb-surface);
    color: var(--color-bb-muted);
    font-size: 11px;
    cursor: pointer;
    transition: color 0.15s ease, border-color 0.15s ease, background-color 0.15s ease;
  }

  .copy-btn:hover {
    color: var(--color-bb-ink-strong);
    border-color: var(--color-bb-line-strong);
    background: var(--color-bb-surface-subtle);
  }

  .footer-path {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--color-bb-subtle);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (max-width: 768px) {
    .sidebar {
      width: 100%;
      position: static;
    }

    .nav-rail {
      flex-direction: row;
      overflow-x: auto;
      gap: 6px;
      padding: 4px;
      background: var(--color-bb-surface-subtle);
      border: 1px solid var(--color-bb-line);
      border-radius: 9px;
      scrollbar-width: none;
    }

    .nav-rail::-webkit-scrollbar {
      display: none;
    }

    .nav-rail::after {
      content: "";
      flex: 0 0 2px;
    }

    .rail-item {
      width: auto;
      flex: 0 0 auto;
      align-items: center;
      padding: 7px 12px;
      border-radius: 6px;
    }

    .rail-item.is-active {
      background: var(--color-bb-surface);
    }

    .rail-item.is-active::before {
      display: none;
    }

    .rail-icon {
      margin-top: 0;
    }

    .rail-sub {
      display: none;
    }

    .rail-dot {
      margin-top: 0;
    }

    .sidebar-footer {
      display: none;
    }
  }
</style>
