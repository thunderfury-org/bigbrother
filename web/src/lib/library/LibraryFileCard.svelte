<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import Check from '@lucide/svelte/icons/check';
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import Copy from '@lucide/svelte/icons/copy';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import {
    ApiError,
    probeLibraryFile,
    type LibraryFileDetailView,
    type PlaybackProbeResult,
  } from '../api';
  import { formatSize } from '../importDisplay';
  import { driveProviderLabel } from '../settingsState';
  import { toasts } from '../toast.svelte';

  interface Props {
    file: LibraryFileDetailView;
    deletingShadowedId?: number | null;
    onDeleteShadowed: (driveFileId: number) => Promise<void> | void;
  }

  let { file, deletingShadowedId = null, onDeleteShadowed }: Props = $props();

  let copied = $state(false);
  let probing = $state(false);
  let selectedUa = $state('');
  let probeResult = $state<PlaybackProbeResult | null>(null);
  let probeError = $state('');
  let confirmShadowedId = $state<number | null>(null);

  const techBadges = $derived(
    [
      file.resolution,
      file.quality,
      file.video_codec,
      file.audio_codec,
      file.hdr,
      file.release_group,
      file.subtitle_lang ? `语言 ${file.subtitle_lang}` : null,
    ].filter((val): val is string => Boolean(val && val.trim().length > 0)),
  );

  async function copyPlaybackUrl() {
    if (!file.playback_url) return;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(file.playback_url);
      }
      copied = true;
      toasts.success('已复制播放链接');
      setTimeout(() => {
        copied = false;
      }, 1800);
    } catch {
      toasts.error('复制失败，请手动复制链接');
    }
  }

  async function runProbe() {
    if (probing) return;
    probing = true;
    probeError = '';
    try {
      probeResult = await probeLibraryFile(file.library_file_id, selectedUa || undefined);
    } catch (err) {
      probeResult = null;
      probeError = err instanceof ApiError ? err.body : String(err);
      toasts.error(`探测失败: ${probeError}`);
    } finally {
      probing = false;
    }
  }
</script>

<article class="file-card" data-testid={`library-file-${file.library_file_id}`}>
  <div class="file-card-head">
    <div class="file-title-wrap">
      <span class="file-role-badge" class:is-subtitle={file.file_role === 'subtitle'}>
        {file.file_role === 'video' ? '主视频' : '字幕'}
      </span>
      <strong class="file-name mono">{file.file_name}</strong>
    </div>
    <span class="file-size mono">{formatSize(file.size)}</span>
  </div>

  {#if techBadges.length > 0}
    <div class="file-tech-row">
      {#each techBadges as badge}
        <span class="tag mono">{badge}</span>
      {/each}
    </div>
  {/if}

  <dl class="file-meta-grid">
    <div class="file-meta-row">
      <dt>绑定网盘源文件</dt>
      <dd>
        <div class="drive-line">
          <HardDrive size={13} />
          <span>
            {file.drive_name}{file.provider ? ` · ${driveProviderLabel(file.provider)}` : ''}
          </span>
          <span
            class="status"
            class:status-succeeded={file.sync_state === 'active'}
            class:status-failed={file.sync_state === 'missing'}
          >
            <span class="pulse-dot"></span>
            {file.sync_state === 'active' ? '有效绑定' : '网盘文件缺失'}
          </span>
        </div>
        <div class="mono path-line">{file.remote_path}</div>
      </dd>
    </div>

    <div class="file-meta-row">
      <dt>{file.file_role === 'video' ? '本地 STRM 路径' : '本地字幕路径'}</dt>
      <dd class="mono path-line">
        {file.file_role === 'video' ? file.strm_rel_path : file.logical_rel_path}
      </dd>
    </div>

    {#if file.playback_url}
      <div class="file-meta-row">
        <dt>播放地址</dt>
        <dd class="playback-url-row">
          <span class="mono path-line playback-url-text">{file.playback_url}</span>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            onclick={() => void copyPlaybackUrl()}
          >
            {#if copied}
              <Check size={12} />
              <span>已复制</span>
            {:else}
              <Copy size={12} />
              <span>复制链接</span>
            {/if}
          </button>
        </dd>
      </div>
    {/if}
  </dl>

  {#if file.file_role === 'video' || file.playback_url}
    <div class="probe-bar">
      <label class="probe-ua-field">
        <span class="probe-ua-label">探测客户端</span>
        <select
          class="select probe-ua-select"
          value={selectedUa}
          onchange={(e) => {
            selectedUa = (e.currentTarget as HTMLSelectElement).value;
          }}
          aria-label="探测客户端"
          disabled={probing}
        >
          <option value="">默认客户端</option>
          <option value="Infuse/7.0">Infuse</option>
          <option value="Emby/4.8">Emby</option>
        </select>
      </label>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={probing}
        onclick={() => void runProbe()}
      >
        <RefreshCw size={12} class={probing ? 'spin' : ''} />
        <span>{probing ? '探测中…' : '302 播放探测'}</span>
      </button>
    </div>
  {/if}

  {#if probeError}
    <div class="probe-result is-error">
      <strong>探测请求失败</strong>
      <span>{probeError}</span>
    </div>
  {:else if probeResult}
    <div class="probe-result" class:is-ok={probeResult.ok} class:is-error={!probeResult.ok}>
      <div class="probe-result-head">
        {#if probeResult.ok}
          <CheckCircle2 size={14} />
          <span>302 探测正常</span>
        {:else}
          <AlertTriangle size={14} />
          <span>302 探测异常</span>
        {/if}
        <span class="mono">状态 {probeResult.http_status}</span>
        <span class="mono">{probeResult.latency_ms} ms</span>
        <span>{probeResult.drive_name}</span>
      </div>
      {#if probeResult.redacted_url}
        <div class="mono path-line">目标直链：{probeResult.redacted_url}</div>
      {/if}
      {#if probeResult.error}
        <div class="probe-error-copy">{probeResult.error}</div>
      {/if}
    </div>
  {/if}

  {#if file.shadowed_files.length > 0}
    <div class="shadowed-box" data-testid={`shadowed-list-${file.library_file_id}`}>
      <div class="shadowed-head">
        <AlertTriangle size={14} />
        <span>同槽位未选用重复文件（{file.shadowed_files.length}）</span>
      </div>
      <p class="shadowed-note">
        已自动优选当前绑定源写入本地 STRM，以下低优先级或同盘副本未参与挂载，不会自动删盘。
      </p>
      <ul class="shadowed-list">
        {#each file.shadowed_files as shadow (shadow.drive_file_id)}
          <li class="shadowed-item">
            <div class="shadowed-item-main">
              <div class="shadowed-item-top">
                <strong>{shadow.drive_name}</strong>
                <span class="mono">{formatSize(shadow.size)}</span>
              </div>
              <div class="mono path-line">{shadow.remote_path}</div>
            </div>
            <div class="shadowed-item-actions">
              {#if confirmShadowedId === shadow.drive_file_id}
                <button
                  type="button"
                  class="btn btn-danger btn-sm"
                  disabled={deletingShadowedId === shadow.drive_file_id}
                  onclick={async () => {
                    await onDeleteShadowed(shadow.drive_file_id);
                    confirmShadowedId = null;
                  }}
                >
                  <Trash2 size={12} />
                  <span>确认清理</span>
                </button>
                <button
                  type="button"
                  class="btn btn-ghost btn-sm"
                  disabled={deletingShadowedId === shadow.drive_file_id}
                  onclick={() => {
                    confirmShadowedId = null;
                  }}
                >
                  取消
                </button>
              {:else}
                <button
                  type="button"
                  class="btn btn-danger-ghost btn-sm"
                  disabled={deletingShadowedId === shadow.drive_file_id}
                  onclick={() => {
                    confirmShadowedId = shadow.drive_file_id;
                  }}
                >
                  <Trash2 size={12} />
                  <span>清理重复文件</span>
                </button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    </div>
  {/if}
</article>

<style>
  .file-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
    background: var(--color-bb-surface-subtle);
  }

  .file-card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .file-title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
  }

  .file-role-badge {
    flex-shrink: 0;
    font-size: 11px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 4px;
    background: var(--color-bb-ok-soft);
    color: var(--color-bb-ok-text);
    border: 1px solid var(--color-bb-ok-border);
  }

  .file-role-badge.is-subtitle {
    background: var(--color-bb-info-soft);
    color: var(--color-bb-info-text);
    border-color: var(--color-bb-info-border);
  }

  .file-name {
    font-size: 13px;
    color: var(--color-bb-ink-strong);
    overflow-wrap: anywhere;
  }

  .file-size {
    flex-shrink: 0;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .file-tech-row {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .file-meta-grid {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .file-meta-row {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .file-meta-row dt {
    font-size: 11px;
    font-weight: 650;
    color: var(--color-bb-muted);
  }

  .file-meta-row dd {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-ink);
  }

  .drive-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 3px;
  }

  .path-line {
    font-size: 12px;
    color: var(--color-bb-ink-secondary);
    overflow-wrap: anywhere;
  }

  .playback-url-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .playback-url-text {
    flex: 1;
    min-width: 180px;
    color: var(--color-bb-mark-text);
  }

  .probe-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--color-bb-line);
  }

  .probe-ua-field {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .probe-ua-label {
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .probe-ua-select {
    min-height: 30px;
    padding: 3px 8px;
    font-size: 12px;
  }

  .probe-result {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 9px 12px;
    border-radius: 6px;
    font-size: 12px;
    border: 1px solid var(--color-bb-line);
  }

  .probe-result.is-ok {
    background: var(--color-bb-ok-soft);
    border-color: var(--color-bb-ok-border);
    color: var(--color-bb-ok-text);
  }

  .probe-result.is-error {
    background: var(--color-bb-danger-soft);
    border-color: var(--color-bb-danger-border);
    color: var(--color-bb-danger-text);
  }

  .probe-result-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    font-weight: 650;
  }

  .probe-error-copy {
    overflow-wrap: anywhere;
  }

  .shadowed-box {
    padding: 10px 12px;
    border-radius: 7px;
    border: 1px solid var(--color-bb-run-border);
    background: var(--color-bb-run-soft);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .shadowed-head {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 700;
    color: var(--color-bb-run-text);
  }

  .shadowed-note {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-ink-secondary);
  }

  .shadowed-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .shadowed-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--color-bb-surface);
    border: 1px solid var(--color-bb-line);
  }

  .shadowed-item-main {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .shadowed-item-top {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--color-bb-ink-strong);
  }

  .shadowed-item-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  :global(.spin) {
    animation: spin-rotate 0.9s linear infinite;
  }

  @keyframes spin-rotate {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }
</style>
