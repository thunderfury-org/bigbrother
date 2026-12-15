<script lang="ts">
  import type { Snippet } from 'svelte';
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Save from '@lucide/svelte/icons/save';
  import type { SectionReloadBadge } from '../settingsState';
  import './settings.css';

  interface ToggleConfig {
    id: string;
    label: string;
    checked: boolean;
    onChange: (checked: boolean) => void;
  }

  interface TestActionConfig {
    testing: boolean;
    onTest: () => void;
  }

  interface Props {
    id: string;
    title: string;
    description: string;
    badge: SectionReloadBadge;
    dirty?: boolean;
    restartPending?: boolean;
    formLabel?: string;
    saving?: boolean;
    disabled?: boolean;
    sectionError?: string;
    toggle?: ToggleConfig;
    testAction?: TestActionConfig;
    onSubmit?: (e: SubmitEvent) => void;
    onReset?: () => void;
    children: Snippet;
  }

  let {
    id,
    title,
    description,
    badge,
    dirty = false,
    restartPending = false,
    formLabel,
    saving = false,
    disabled = false,
    sectionError = '',
    toggle,
    testAction,
    onSubmit,
    onReset,
    children,
  }: Props = $props();

  const bodyMuted = $derived(Boolean(toggle && !toggle.checked));
  const testDisabled = $derived(Boolean(disabled || testAction?.testing || saving || dirty));
</script>

<section {id} class="s-band">
  <div class="s-meta">
    <div class="s-meta-title-row">
      <h3 class="s-meta-title">{title}</h3>
    </div>
    <div class="s-meta-badges">
      <span
        class="s-pill"
        class:is-live={badge.kind === 'live'}
        class:is-warn={badge.kind === 'restart'}
        class:is-readonly={badge.kind === 'readonly'}
      >
        {badge.label}
      </span>
      {#if dirty}
        <span class="s-pill is-dirty">未保存</span>
      {/if}
    </div>
    <p class="s-meta-desc">{description}</p>
  </div>

  {#if formLabel}
    <form
      class="s-surface"
      class:is-highlighted={restartPending || dirty}
      aria-label={formLabel}
      aria-busy={disabled || undefined}
      novalidate
      onsubmit={onSubmit}
    >
      <fieldset class="s-fieldset" {disabled}>
        {#if toggle}
          <div class="toggle-bar">
            <div class="toggle-meta">
              <span class="toggle-title">{toggle.label}</span>
              <span class="toggle-state" class:is-on={toggle.checked}>
                {toggle.checked ? '已启用' : '未启用'}
              </span>
            </div>
            <label class="bb-switch" for={toggle.id}>
              <input
                id={toggle.id}
                type="checkbox"
                class="bb-switch-input"
                checked={toggle.checked}
                {disabled}
                aria-label={toggle.label}
                onchange={(e) => toggle.onChange(e.currentTarget.checked)}
              />
              <span class="bb-switch-track" aria-hidden="true">
                <span class="bb-switch-thumb"></span>
              </span>
            </label>
          </div>
        {/if}

        <div class="s-surface-body" class:is-muted={bodyMuted}>
          {#if sectionError}
            <div class="banner banner-error surface-error">{sectionError}</div>
          {/if}

          {@render children()}
        </div>

        <div class="s-surface-footer">
          <div class="s-footer-left">
            {#if testAction}
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={testDisabled}
                title={dirty ? '请先保存更改后再测试已保存配置' : '针对当前已保存配置执行只读连通性测试'}
                onclick={testAction.onTest}
              >
                <CheckCircle2 size={14} />
                <span>{testAction.testing ? '测试中...' : '测试连接'}</span>
              </button>
              {#if dirty}
                <span class="s-dirty-lock-hint">请先保存更改后再测试</span>
              {/if}
            {/if}
          </div>

          <div class="s-footer-right">
            {#if dirty && onReset}
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={disabled || saving}
                onclick={onReset}
              >
                <RotateCcw size={14} />
                <span>放弃修改</span>
              </button>
            {/if}
            <button
              type="submit"
              class={dirty ? 'btn btn-primary btn-sm' : 'btn s-btn-muted btn-sm'}
              disabled={disabled || !dirty || saving}
            >
              <Save size={14} />
              <span>{saving ? '保存中...' : '保存更改'}</span>
            </button>
          </div>
        </div>
      </fieldset>
    </form>
  {:else}
    <article class="s-surface s-surface-readonly" aria-label={title}>
      <div class="s-surface-body">
        {@render children()}
      </div>
    </article>
  {/if}
</section>

<style>
  .toggle-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 13px 20px;
    background: rgba(10, 14, 20, 0.35);
    border-bottom: 1px solid var(--color-bb-line);
  }

  .toggle-meta {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .toggle-title {
    font-size: 13px;
    font-weight: 600;
    color: #f8fafc;
  }

  .toggle-state {
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .toggle-state.is-on {
    color: #34d399;
  }

  .surface-error {
    margin-bottom: 0;
  }

  @media (max-width: 640px) {
    .toggle-bar {
      padding: 12px 16px;
    }
  }
</style>
