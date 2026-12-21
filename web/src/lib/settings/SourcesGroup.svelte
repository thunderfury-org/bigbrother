<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import type {
    BuiltinIntegrationTestTarget,
    EditableConfigSection,
    IntegrationCheckResult,
    IntegrationTestTarget,
  } from '../api';
  import IntegrationCheckFeedback from '../IntegrationCheckFeedback.svelte';
  import SecretField from '../SecretField.svelte';
  import {
    sectionReloadBadge,
    sourceSiteProviderLabel,
    type DirtySectionsMap,
    type SecretFieldState,
    type SettingsDrafts,
    type SourceSiteDraft,
  } from '../settingsState';
  import ConfirmDialog from '../ui/ConfirmDialog.svelte';
  import SettingsSectionBand from './SettingsSectionBand.svelte';
  import './settings.css';

  interface Props {
    drafts: SettingsDrafts;
    pendingRestartSections: readonly string[];
    dirtyMap: DirtySectionsMap;
    dirtySites: Record<string, boolean>;
    saving: Partial<Record<EditableConfigSection, boolean>>;
    savingSites: Record<string, boolean>;
    deletingSiteId: string | null;
    refreshing?: boolean;
    sectionError: Partial<Record<EditableConfigSection, string>>;
    fieldErrors: Partial<Record<EditableConfigSection, Record<string, string>>>;
    siteErrors: Record<string, string>;
    siteFieldErrors: Record<string, Record<string, string>>;
    createSiteDraft: SourceSiteDraft | null;
    creatingSite: boolean;
    createSiteError: string;
    createSiteFieldErrors: Record<string, string>;
    testingIntegration: Partial<Record<IntegrationTestTarget, boolean>>;
    integrationResults: Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>;
    onRunTest: (target: BuiltinIntegrationTestTarget) => void;
    onRunSiteTest: (siteId: string) => void;
    onResetSection: (section: EditableConfigSection) => void;
    onSubmitSourcesTelegram: (e: SubmitEvent) => void;
    onSubmitSourcesParsers: (e: SubmitEvent) => void;
    onOpenCreateSite: () => void;
    onCancelCreateSite: () => void;
    onSubmitCreateSite: (e: SubmitEvent) => void;
    onSubmitSite: (siteId: string, e: SubmitEvent) => void;
    onResetSite: (siteId: string) => void;
    onDeleteSite: (siteId: string) => void;
  }

  let {
    drafts = $bindable(),
    pendingRestartSections,
    dirtyMap,
    dirtySites,
    saving,
    savingSites,
    deletingSiteId,
    refreshing = false,
    sectionError,
    fieldErrors,
    siteErrors,
    siteFieldErrors,
    createSiteDraft = $bindable(),
    creatingSite,
    createSiteError,
    createSiteFieldErrors,
    testingIntegration,
    integrationResults,
    onRunTest,
    onRunSiteTest,
    onResetSection,
    onSubmitSourcesTelegram,
    onSubmitSourcesParsers,
    onOpenCreateSite,
    onCancelCreateSite,
    onSubmitCreateSite,
    onSubmitSite,
    onResetSite,
    onDeleteSite,
  }: Props = $props();

  let confirmingDeleteSite = $state<SourceSiteDraft | null>(null);
</script>

<div class="sources-stack">
  <div class="settings-grid">
    <SettingsSectionBand
      id="section-sources-telegram"
      title="Telegram 消息源"
      description="入站消息轮询与私聊指令回复；关闭长轮询后仍可由通知渠道复用此 Bot 凭据。"
      badge={sectionReloadBadge('sources.telegram', pendingRestartSections)}
      dirty={dirtyMap['sources.telegram']}
      formLabel="Telegram 消息源"
      saving={Boolean(saving['sources.telegram'])}
      disabled={refreshing}
      sectionError={sectionError['sources.telegram'] ?? ''}
      toggle={{
        id: 'sources-telegram-enabled',
        label: '启用消息源轮询',
        checked: drafts.sources_telegram.enabled,
        onChange: (checked) => (drafts.sources_telegram.enabled = checked),
      }}
      testAction={{
        testing: Boolean(testingIntegration['sources.telegram']),
        onTest: () => onRunTest('sources.telegram'),
      }}
      onSubmit={onSubmitSourcesTelegram}
      onReset={() => onResetSection('sources.telegram')}
    >
      <SecretField
        id="sources-telegram-bot-token"
        label="Bot Token"
        field={drafts.sources_telegram.bot_token}
        error={fieldErrors['sources.telegram']?.bot_token}
        disabled={refreshing}
        hint="停用轮询或留空时不会建立长轮询连接，也不会刷屏报错。"
        onchange={(next: SecretFieldState) => (drafts.sources_telegram.bot_token = next)}
      />

      <div class="s-row-2">
        <div class="s-field">
          <label class="s-label" for="sources-telegram-user-id">操作者 User ID</label>
          <input
            id="sources-telegram-user-id"
            type="number"
            min="0"
            class="s-input mono tabular-nums"
            class:is-invalid={Boolean(fieldErrors['sources.telegram']?.user_id)}
            bind:value={drafts.sources_telegram.user_id}
            disabled={refreshing}
          />
          {#if fieldErrors['sources.telegram']?.user_id}
            <p class="s-error">{fieldErrors['sources.telegram'].user_id}</p>
          {:else}
            <p class="s-hint">仅允许非负整数。</p>
          {/if}
        </div>

        <div class="s-field">
          <label class="s-label" for="sources-telegram-api-url">自定义 Bot API 地址</label>
          <input
            id="sources-telegram-api-url"
            type="url"
            class="s-input mono"
            class:is-invalid={Boolean(fieldErrors['sources.telegram']?.api_url)}
            bind:value={drafts.sources_telegram.api_url}
            disabled={refreshing}
            placeholder="https://api.telegram.org"
          />
          {#if fieldErrors['sources.telegram']?.api_url}
            <p class="s-error">{fieldErrors['sources.telegram'].api_url}</p>
          {:else}
            <p class="s-hint">可选，留空使用官方默认地址。</p>
          {/if}
        </div>
      </div>

      <IntegrationCheckFeedback
        testing={Boolean(testingIntegration['sources.telegram'])}
        result={integrationResults['sources.telegram'] ?? null}
      />
    </SettingsSectionBand>

    <SettingsSectionBand
      id="section-sources-parsers"
      title="115 分享解析"
      description="匿名解析公开 115 分享链接的请求限流间隔。"
      badge={sectionReloadBadge('sources.parsers', pendingRestartSections)}
      dirty={dirtyMap['sources.parsers']}
      formLabel="115 分享解析"
      saving={Boolean(saving['sources.parsers'])}
      disabled={refreshing}
      sectionError={sectionError['sources.parsers'] ?? ''}
      onSubmit={onSubmitSourcesParsers}
      onReset={() => onResetSection('sources.parsers')}
    >
      <div class="s-field">
        <label class="s-label" for="pan115-interval">请求最小间隔（毫秒）</label>
        <input
          id="pan115-interval"
          type="number"
          min="0"
          max="60000"
          class="s-input mono tabular-nums"
          class:is-invalid={Boolean(fieldErrors['sources.parsers']?.['pan115.request_interval_ms'])}
          bind:value={drafts.sources_parsers.request_interval_ms}
          disabled={refreshing}
        />
        {#if fieldErrors['sources.parsers']?.['pan115.request_interval_ms']}
          <p class="s-error">{fieldErrors['sources.parsers']['pan115.request_interval_ms']}</p>
        {:else}
          <p class="s-hint">允许范围 0 至 60000 毫秒；独立于已登录的 115 媒体网盘。</p>
        {/if}
      </div>
    </SettingsSectionBand>
  </div>

  <section id="section-sources-sites" class="sites-section" aria-label="分享社区站点">
    <div class="s-surface sites-toolbar">
      <header class="s-card-head sites-toolbar-head">
        <div class="s-card-head-main">
          <div class="s-card-title-row">
            <h3 class="s-card-title">分享社区站点</h3>
            <span class="s-pill is-live">即时生效</span>
            <span class="s-pill tabular-nums">{drafts.sources_sites.length} 个站点</span>
          </div>
          <!-- ADR-0010 interim boundary: multi-site CRUD & per-site probe are live; runtime search/unlock currently uses the first enabled site until multi-site dispatch lands. -->
          <p class="s-card-desc">
            支持维护并逐个测试多个分享社区站点；当前运行时搜索与回复解锁优先使用首个已启用站点（后续将支持多站点协同调度）。
          </p>
        </div>

        <div class="s-card-head-right">
          <button
            type="button"
            class="btn btn-primary btn-sm"
            disabled={refreshing || creatingSite || Boolean(createSiteDraft)}
            onclick={onOpenCreateSite}
          >
            <Plus size={14} />
            <span>添加分享站点</span>
          </button>
        </div>
      </header>
    </div>

    {#if createSiteDraft}
      <form
        class="s-surface is-highlighted"
        aria-label="添加分享站点"
        novalidate
        onsubmit={onSubmitCreateSite}
      >
        <fieldset class="s-fieldset" disabled={refreshing || creatingSite}>
          <header class="s-card-head">
            <div class="s-card-head-main">
              <div class="s-card-title-row">
                <h4 class="s-card-title">新建分享站点</h4>
                <span class="s-pill is-dirty">新建草稿</span>
              </div>
              <p class="s-card-desc">当前支持 123 分享社区协议，后续将持续接入更多站点类型。</p>
            </div>
          </header>

          <div class="s-surface-body">
            {#if createSiteError}
              <div class="banner banner-error surface-error">{createSiteError}</div>
            {/if}

            <div class="s-row-2">
              <div class="s-field">
                <label class="s-label" for="new-site-id">站点 ID</label>
                <input
                  id="new-site-id"
                  type="text"
                  class="s-input mono"
                  class:is-invalid={Boolean(createSiteFieldErrors.id)}
                  bind:value={createSiteDraft.site_id}
                />
                {#if createSiteFieldErrors.id}
                  <p class="s-error">{createSiteFieldErrors.id}</p>
                {/if}
              </div>

              <div class="s-field">
                <label class="s-label" for="new-site-name">站点名称</label>
                <input
                  id="new-site-name"
                  type="text"
                  class="s-input"
                  class:is-invalid={Boolean(createSiteFieldErrors.name)}
                  bind:value={createSiteDraft.name}
                  placeholder="123 分享社区"
                />
              </div>
            </div>

            <div class="s-row-2">
              <div class="s-field">
                <label class="s-label" for="new-site-base-url">社区地址</label>
                <input
                  id="new-site-base-url"
                  type="url"
                  class="s-input mono"
                  class:is-invalid={Boolean(createSiteFieldErrors.base_url)}
                  bind:value={createSiteDraft.base_url}
                  placeholder="https://123panfx.com"
                />
                {#if createSiteFieldErrors.base_url}
                  <p class="s-error">{createSiteFieldErrors.base_url}</p>
                {/if}
              </div>

              <div class="s-field">
                <label class="s-label" for="new-site-reply">自动回复文案</label>
                <input
                  id="new-site-reply"
                  type="text"
                  class="s-input"
                  bind:value={createSiteDraft.reply_message}
                  placeholder="感谢分享，太棒了！"
                />
              </div>
            </div>

            <SecretField
              id="new-site-cookie"
              label="会话 Cookie"
              field={createSiteDraft.cookie}
              error={createSiteFieldErrors.cookie}
              disabled={refreshing || creatingSite}
              hint="用于访问需要登录或回复可见的帖子。"
              onchange={(next: SecretFieldState) => {
                if (createSiteDraft) createSiteDraft.cookie = next;
              }}
            />
          </div>

          <div class="s-surface-footer">
            <div class="s-footer-left"></div>
            <div class="s-footer-right">
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={creatingSite}
                onclick={onCancelCreateSite}
              >
                取消
              </button>
              <button type="submit" class="btn btn-primary btn-sm" disabled={creatingSite}>
                <span>{creatingSite ? '添加中...' : '确认添加'}</span>
              </button>
            </div>
          </div>
        </fieldset>
      </form>
    {/if}

    {#if drafts.sources_sites.length === 0 && !createSiteDraft}
      <div class="s-surface sites-empty">
        <p class="sites-empty-title">尚未配置分享社区站点</p>
        <p class="sites-empty-sub">添加 123 分享社区等站点后即可在「社区搜索」中检索并导入分享贴。</p>
      </div>
    {:else if drafts.sources_sites.length > 0}
      <div class="settings-grid">
        {#each drafts.sources_sites as site (site.site_id)}
          {@const siteId = site.site_id}
          {@const testKey = `site:${siteId}` as IntegrationTestTarget}
          {@const siteLabel = site.name.trim() || siteId}
          <SettingsSectionBand
            id={`section-site-${siteId}`}
            title={siteLabel}
            description={`站点 ID：${siteId} · ${sourceSiteProviderLabel(site.provider)}`}
            badge={sectionReloadBadge('sources.sites', pendingRestartSections)}
            dirty={Boolean(dirtySites[siteId])}
            formLabel={siteLabel}
            saving={Boolean(savingSites[siteId])}
            disabled={refreshing || deletingSiteId === siteId}
            sectionError={siteErrors[siteId] ?? ''}
            toggle={{
              id: `site-enabled-${siteId}`,
              label: '启用站点',
              checked: site.enabled,
              onChange: (checked) => (site.enabled = checked),
            }}
            testAction={{
              testing: Boolean(testingIntegration[testKey]),
              onTest: () => onRunSiteTest(siteId),
            }}
            onSubmit={(e) => onSubmitSite(siteId, e)}
            onReset={() => onResetSite(siteId)}
          >
            {#snippet extraActions()}
              <button
                type="button"
                class="btn btn-danger-ghost btn-sm"
                disabled={refreshing || Boolean(savingSites[siteId]) || deletingSiteId === siteId}
                onclick={() => (confirmingDeleteSite = site)}
              >
                <Trash2 size={13} />
                <span>删除</span>
              </button>
            {/snippet}

            <div class="s-field">
              <label class="s-label" for={`site-name-${siteId}`}>站点名称</label>
              <input
                id={`site-name-${siteId}`}
                type="text"
                class="s-input"
                class:is-invalid={Boolean(siteFieldErrors[siteId]?.name)}
                bind:value={site.name}
                disabled={refreshing}
                placeholder="123 分享社区"
              />
              {#if siteFieldErrors[siteId]?.name}
                <p class="s-error">{siteFieldErrors[siteId].name}</p>
              {/if}
            </div>

            <div class="s-field">
              <label class="s-label" for={`site-base-url-${siteId}`}>社区地址</label>
              <input
                id={`site-base-url-${siteId}`}
                type="url"
                class="s-input mono"
                class:is-invalid={Boolean(siteFieldErrors[siteId]?.base_url)}
                bind:value={site.base_url}
                disabled={refreshing}
                placeholder="https://123panfx.com"
              />
              {#if siteFieldErrors[siteId]?.base_url}
                <p class="s-error">{siteFieldErrors[siteId].base_url}</p>
              {/if}
            </div>

            <SecretField
              id={`site-cookie-${siteId}`}
              label="会话 Cookie"
              field={site.cookie}
              error={siteFieldErrors[siteId]?.cookie}
              disabled={refreshing}
              hint="用于访问需要登录或回复可见的帖子；留空保持不变。"
              onchange={(next: SecretFieldState) => (site.cookie = next)}
            />

            <div class="s-field">
              <label class="s-label" for={`site-reply-${siteId}`}>自动回复文案</label>
              <input
                id={`site-reply-${siteId}`}
                type="text"
                class="s-input"
                class:is-invalid={Boolean(siteFieldErrors[siteId]?.reply_message)}
                bind:value={site.reply_message}
                disabled={refreshing}
                placeholder="感谢分享，太棒了！"
              />
              {#if siteFieldErrors[siteId]?.reply_message}
                <p class="s-error">{siteFieldErrors[siteId].reply_message}</p>
              {/if}
            </div>

            <IntegrationCheckFeedback
              testing={Boolean(testingIntegration[testKey])}
              result={integrationResults[testKey] ?? null}
            />
          </SettingsSectionBand>
        {/each}
      </div>
    {/if}
  </section>
</div>

<ConfirmDialog
  open={confirmingDeleteSite !== null}
  title="确认删除分享站点"
  description={confirmingDeleteSite
    ? `确定要删除分享站点「${confirmingDeleteSite.name || confirmingDeleteSite.site_id}」(${confirmingDeleteSite.site_id}) 吗？`
    : ''}
  confirmLabel={deletingSiteId ? '删除中...' : '确认删除'}
  loading={Boolean(deletingSiteId)}
  onConfirm={() => {
    const target = confirmingDeleteSite;
    confirmingDeleteSite = null;
    if (target) onDeleteSite(target.site_id);
  }}
  onCancel={() => {
    confirmingDeleteSite = null;
  }}
/>

<style>
  .sources-stack,
  .sites-section {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .sites-toolbar-head {
    border-bottom: none;
    background: transparent;
  }

  .sites-empty {
    padding: 32px 24px;
    text-align: center;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .sites-empty-title {
    margin: 0;
    font-size: 14.5px;
    font-weight: 600;
    color: var(--color-bb-ink-strong);
  }

  .sites-empty-sub {
    margin: 0;
    font-size: 12.5px;
    color: var(--color-bb-muted);
  }
</style>
