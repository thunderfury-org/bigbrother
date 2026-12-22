<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';
  import type {
    DriveAuthBannerInfo,
    DriveModalTarget,
    ReadinessItem,
    SettingsGroupId,
  } from '../settingsState';

  interface Props {
    items: ReadinessItem[];
    authAlert: DriveAuthBannerInfo | null;
    pendingRestartLabels: string[];
    activeGroup: SettingsGroupId;
    activeDriveModal?: DriveModalTarget | null;
    onNavigate: (
      group: SettingsGroupId,
      anchorId?: string,
      driveTarget?: DriveModalTarget | null,
    ) => void;
  }

  let {
    items,
    authAlert,
    pendingRestartLabels,
    activeGroup,
    activeDriveModal = null,
    onNavigate,
  }: Props = $props();

  const coreItems = $derived(items.filter((item) => item.required));
  const optionalItems = $derived(items.filter((item) => !item.required));
  const coreReadyCount = $derived(coreItems.filter((item) => item.tone === 'ok').length);
  const hasAlerts = $derived(authAlert !== null || pendingRestartLabels.length > 0);
</script>

<section class="readiness-shell" aria-label="系统链路就绪状态">
  <div class="readiness-bar">
    <div class="readiness-summary">
      <span class="readiness-caption">核心链路</span>
      <span class="readiness-fraction mono tabular-nums">{coreReadyCount}/{coreItems.length}</span>
    </div>

    <div class="readiness-nodes">
      <div class="readiness-core-track">
        {#each coreItems as item, idx (item.id)}
          {#if idx > 0}
            <span class="readiness-arrow" aria-hidden="true">
              <ChevronRight size={13} />
            </span>
          {/if}
          <button
            type="button"
            class="readiness-node"
            onclick={() =>
              onNavigate(item.group, item.anchorId, item.group === 'drives' ? null : undefined)}
          >
            <span class={`led led-${item.tone}`} aria-hidden="true"></span>
            <span class="node-label">{item.label}</span>
            <span class={`node-status is-${item.tone}`}>{item.statusLabel}</span>
          </button>
        {/each}
      </div>

      {#if optionalItems.length > 0}
        <span class="readiness-sep" aria-hidden="true"></span>
        <div class="readiness-optional-track">
          {#each optionalItems as item (item.id)}
            <button
              type="button"
              class="readiness-node is-optional"
              onclick={() => onNavigate(item.group, item.anchorId)}
            >
              <span class={`led led-${item.tone}`} aria-hidden="true"></span>
              <span class="node-label">{item.label}</span>
              <span class={`node-status is-${item.tone}`}>{item.statusLabel}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>

  {#if hasAlerts}
    <div class="readiness-drawer">
      {#if authAlert}
        <div
          class="readiness-alert"
          class:is-danger={authAlert.tone === 'danger'}
          class:is-warn={authAlert.tone === 'warn'}
          role="status"
        >
          <div class="alert-main">
            <AlertTriangle size={16} class="alert-icon" />
            <div class="alert-copy">
              <strong>{authAlert.title}</strong>
              <span>{authAlert.detail}</span>
            </div>
          </div>
          {#if activeGroup !== 'drives' || (authAlert.targetDriveId !== null && activeDriveModal !== authAlert.targetDriveId)}
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onclick={() => onNavigate('drives', undefined, authAlert.targetDriveId)}
            >
              前往处理
            </button>
          {/if}
        </div>
      {/if}

      {#if pendingRestartLabels.length > 0}
        <div class="readiness-alert is-warn" role="status">
          <div class="alert-main">
            <RotateCw size={16} class="alert-icon" />
            <div class="alert-copy">
              <strong>需重启 BigBrother 服务后生效：{pendingRestartLabels.join('、')}</strong>
              <span>将字段改回启动时的值并保存后提醒会自动消除。</span>
            </div>
          </div>
          {#if activeGroup !== 'media' && pendingRestartLabels.some((label) => label !== 'Web 控制台')}
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onclick={() => onNavigate('media', 'section-media-server')}
            >
              查看服务项
            </button>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</section>

<style>
  .readiness-shell {
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-line);
    border-radius: 10px;
    overflow: hidden;
  }

  .readiness-bar {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 8px 14px;
    flex-wrap: wrap;
  }

  .readiness-summary {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    padding-right: 12px;
    border-right: 1px solid var(--color-bb-line);
    flex-shrink: 0;
  }

  .readiness-caption {
    font-size: 12px;
    font-weight: 600;
    color: var(--color-bb-muted);
  }

  .readiness-fraction {
    font-size: 12px;
    font-weight: 650;
    color: var(--color-bb-ink-strong);
  }

  .readiness-nodes {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    flex-wrap: wrap;
  }

  .readiness-core-track {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .readiness-optional-track {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .readiness-arrow {
    color: var(--color-bb-subtle);
    display: inline-flex;
    align-items: center;
  }

  .readiness-sep {
    width: 1px;
    height: 16px;
    background: var(--color-bb-line);
    margin: 0 2px;
  }

  .readiness-node {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--color-bb-ink);
    font-size: 12px;
    cursor: pointer;
    transition: background-color 0.15s ease, border-color 0.15s ease;
  }

  .readiness-node:hover {
    background: var(--color-bb-surface-subtle);
    border-color: var(--color-bb-line);
  }

  .led {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .led-ok {
    background: var(--color-bb-ok);
  }

  .led-warn {
    background: var(--color-bb-run);
  }

  .led-danger {
    background: var(--color-bb-danger);
  }

  .led-muted {
    background: var(--color-bb-subtle);
  }

  .led-optional {
    background: transparent;
    border: 1.5px solid var(--color-bb-subtle);
  }

  .node-label {
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .node-status {
    font-size: 11.5px;
    color: var(--color-bb-muted);
  }

  .node-status.is-ok {
    color: var(--color-bb-ok-text);
  }

  .node-status.is-warn {
    color: var(--color-bb-run-text);
  }

  .node-status.is-danger {
    color: var(--color-bb-danger-text);
  }

  .readiness-drawer {
    border-top: 1px solid var(--color-bb-line);
    display: flex;
    flex-direction: column;
  }

  .readiness-alert {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    font-size: 12.5px;
    border-top: 1px solid var(--color-bb-line);
  }

  .readiness-alert:first-child {
    border-top: 0;
  }

  .readiness-alert.is-warn {
    background: var(--color-bb-run-soft);
    color: var(--color-bb-run-text);
  }

  .readiness-alert.is-danger {
    background: var(--color-bb-danger-soft);
    color: var(--color-bb-danger-text);
  }

  .alert-main {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    min-width: 0;
  }

  .readiness-alert :global(.alert-icon) {
    flex-shrink: 0;
    margin-top: 2px;
  }

  .alert-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .alert-copy strong {
    font-weight: 650;
    line-height: 1.4;
  }

  .alert-copy span {
    font-size: 12px;
    opacity: 0.88;
    line-height: 1.45;
  }

  @media (max-width: 768px) {
    .readiness-bar {
      flex-direction: column;
      align-items: stretch;
      gap: 10px;
      padding: 12px;
    }

    .readiness-summary {
      padding-right: 0;
      border-right: 0;
      justify-content: space-between;
    }

    .readiness-nodes {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 8px;
    }

    .readiness-core-track,
    .readiness-optional-track {
      display: contents;
    }

    .readiness-arrow,
    .readiness-sep {
      display: none;
    }

    .readiness-node {
      width: 100%;
      justify-content: flex-start;
      background: var(--color-bb-surface-subtle);
      border-color: var(--color-bb-line);
      padding: 8px 10px;
    }

    .node-status {
      margin-left: auto;
    }

    .readiness-alert {
      flex-direction: column;
      align-items: flex-start;
    }
  }
</style>
