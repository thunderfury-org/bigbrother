<script lang="ts">
  import type { IntegrationCheckResult } from './api';
  import { formatDriveTimestamp, formatIntegrationCheckDetails } from './settingsState';

  let {
    testing = false,
    result = null,
  }: {
    testing?: boolean;
    result?: IntegrationCheckResult | null;
  } = $props();

  const detailChips = $derived(formatIntegrationCheckDetails(result?.details));
</script>

{#if testing}
  <div class="check-box is-testing" role="status" aria-live="polite">
    <div class="check-header">
      <strong>正在测试当前已保存配置的连通性...</strong>
    </div>
    <p class="check-msg">仅执行只读探测，不会产生写入或发帖操作。</p>
  </div>
{:else if result}
  <div
    class="check-box"
    class:is-ok={result.ok}
    class:is-fail={!result.ok}
    role="status"
    aria-live="polite"
  >
    <div class="check-header">
      <strong>连接测试：{result.ok ? '成功' : '失败'}</strong>
      <span class="mono">{formatDriveTimestamp(result.checked_at)}</span>
    </div>
    <p class="check-msg">{result.message}</p>
    {#if result.error}
      <p class="check-err">{result.error}</p>
    {/if}
    {#if detailChips.length > 0}
      <div class="detail-chips">
        {#each detailChips as chip (chip)}
          <span class="detail-chip mono">{chip}</span>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .check-box {
    padding: 10px 12px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-line);
    background: rgba(10, 14, 20, 0.7);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .check-box.is-testing {
    border-color: rgba(56, 189, 248, 0.32);
    background: rgba(56, 189, 248, 0.08);
  }

  .check-box.is-ok {
    border-color: rgba(16, 185, 129, 0.32);
    background: rgba(16, 185, 129, 0.08);
  }

  .check-box.is-fail {
    border-color: rgba(244, 63, 94, 0.38);
    background: rgba(244, 63, 94, 0.08);
  }

  .check-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12px;
    color: #ffffff;
  }

  .check-header span {
    font-size: 11px;
    color: var(--color-bb-muted);
  }

  .check-msg {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-ink);
  }

  .check-err {
    margin: 0;
    font-size: 12px;
    color: #fda4af;
    overflow-wrap: anywhere;
  }

  .detail-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  .detail-chip {
    font-size: 11px;
    padding: 2px 7px;
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: rgba(255, 255, 255, 0.05);
    color: #e2e8f0;
  }
</style>
