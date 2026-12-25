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
    title?: string;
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
    extraActions?: Snippet;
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
    extraActions,
    children,
  }: Props = $props();

  const bodyMuted = $derived(Boolean(toggle && !toggle.checked));
  const testDisabled = $derived(Boolean(disabled || testAction?.testing || saving || dirty));
</script>

<section {id} class="s-band-wrap">
  {#if formLabel}
    <form
      class={['s-surface', { "is-highlighted": restartPending || dirty }]}
      aria-label={formLabel}
      aria-busy={disabled || undefined}
      novalidate
      onsubmit={onSubmit}
    >
      <fieldset class="s-fieldset" {disabled}>
        <header class="s-card-head">
          <div class="s-card-head-main">
            <div class="s-card-title-row">
              <h3 class="s-card-title">{title}</h3>
              <span
                class={['s-pill', { "is-live": badge.kind === 'live', "is-warn": badge.kind === 'restart', "is-readonly": badge.kind === 'readonly' }]}
              >
                {badge.label}
              </span>
              {#if dirty}
                <span class="s-pill is-dirty">未保存</span>
              {/if}
            </div>
            <p class="s-card-desc">{description}</p>
          </div>

          {#if toggle}
            <div class="s-card-head-right toggle-inline">
              <span class={['toggle-state', { "is-on": toggle.checked }]}>
                {toggle.checked ? '已启用' : '未启用'}
              </span>
              <label class="bb-switch" for={toggle.id} title={toggle.label}>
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
        </header>

        <div class={['s-surface-body', { "is-muted": bodyMuted }]}>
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
                title={dirty
                  ? '请先保存更改后再测试已保存配置'
                  : (testAction.title ?? '针对当前已保存配置执行只读连通性测试')}
                onclick={testAction.onTest}
              >
                <CheckCircle2 size={14} />
                <span>{testAction.testing ? '测试中...' : '测试连接'}</span>
              </button>
              {#if dirty}
                <span class="s-dirty-lock-hint">请先保存更改后再测试</span>
              {/if}
            {/if}
            {#if extraActions}
              {@render extraActions()}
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
      <header class="s-card-head">
        <div class="s-card-head-main">
          <div class="s-card-title-row">
            <h3 class="s-card-title">{title}</h3>
            <span class="s-pill is-readonly">{badge.label}</span>
          </div>
          <p class="s-card-desc">{description}</p>
        </div>
      </header>
      <div class="s-surface-body">
        {@render children()}
      </div>
    </article>
  {/if}
</section>

<style>
  .s-band-wrap {
    min-width: 0;
  }

  .toggle-inline {
    padding-top: 2px;
  }

  .toggle-state {
    font-size: 12px;
    font-weight: 550;
    color: var(--color-bb-muted);
    white-space: nowrap;
  }

  .toggle-state.is-on {
    color: var(--color-bb-ok-text);
  }

  .surface-error {
    margin-bottom: 0;
  }
</style>
