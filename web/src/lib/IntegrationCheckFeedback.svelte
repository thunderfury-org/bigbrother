<script lang="ts">
  import type { IntegrationCheckResult } from './api';
  import { formatDriveTimestamp, formatIntegrationCheckDetails } from './settingsState';
  import './settings/settings.css';

  let {
    testing = false,
    result = null,
    testingHint = '仅执行只读探测，不会产生写入或发帖操作。',
  }: {
    testing?: boolean;
    result?: IntegrationCheckResult | null;
    testingHint?: string;
  } = $props();

  const detailChips = $derived(formatIntegrationCheckDetails(result?.details));
</script>

{#if testing}
  <div class="check-strip is-testing" role="status" aria-live="polite">
    <div class="check-header">
      <span class="check-title">
        <span class="check-dot is-testing"></span>
        <strong>正在测试已保存配置的连通性…</strong>
      </span>
    </div>
    <p class="check-msg">{testingHint}</p>
  </div>
{:else if result}
  <div
    class={['check-strip', { "is-ok": result.ok, "is-fail": !result.ok }]}
    role="status"
    aria-live="polite"
  >
    <div class="check-header">
      <span class="check-title">
        <span class={['check-dot', { "is-ok": result.ok, "is-fail": !result.ok }]}></span>
        <strong>{result.ok ? '连接测试通过' : '连接测试失败'}</strong>
      </span>
      <span class="check-time mono tabular-nums">{formatDriveTimestamp(result.checked_at)}</span>
    </div>
    <p class="check-msg">{result.message}</p>
    {#if result.error}
      <p class="check-err">{result.error}</p>
    {/if}
    {#if detailChips.length > 0}
      <div class="detail-chips">
        {#each detailChips as chip (chip)}
          <span class="detail-chip mono tabular-nums">{chip}</span>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .check-strip {
    padding: 12px 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .check-strip.is-testing {
    border-color: var(--color-bb-info-border);
    background: var(--color-bb-info-soft);
  }

  .check-strip.is-ok {
    border-color: var(--color-bb-ok-border);
    background: var(--color-bb-ok-soft);
  }

  .check-strip.is-fail {
    border-color: var(--color-bb-danger-border);
    background: var(--color-bb-danger-soft);
  }

  .check-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12.5px;
    color: var(--color-bb-ink-strong);
  }

  .check-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .check-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .check-dot.is-testing {
    background: var(--color-bb-info);
  }

  .check-dot.is-ok {
    background: var(--color-bb-ok);
  }

  .check-dot.is-fail {
    background: var(--color-bb-danger);
  }

  .check-time {
    font-size: 11.5px;
    color: var(--color-bb-muted);
  }

  .check-msg {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--color-bb-ink);
  }

  .check-err {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-danger-text);
    overflow-wrap: anywhere;
  }

  .detail-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  .detail-chip {
    font-size: 11.5px;
    padding: 2px 8px;
    border-radius: 4px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface);
    color: var(--color-bb-ink-secondary);
  }
</style>
