<script lang="ts">
  import { onMount } from 'svelte';
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Skeleton from '../lib/Skeleton.svelte';
  import ErrorState from '../lib/ui/ErrorState.svelte';
  import DrivesGroup from '../lib/settings/DrivesGroup.svelte';
  import MediaGroup from '../lib/settings/MediaGroup.svelte';
  import MetadataGroup from '../lib/settings/MetadataGroup.svelte';
  import NotificationsGroup from '../lib/settings/NotificationsGroup.svelte';
  import SettingsReadinessBar from '../lib/settings/SettingsReadinessBar.svelte';
  import SettingsSidebar from '../lib/settings/SettingsSidebar.svelte';
  import SourcesGroup from '../lib/settings/SourcesGroup.svelte';
  import { createSettingsController } from '../lib/settings/settingsController.svelte';
  import '../lib/settings/settings.css';

  const ctrl = createSettingsController();

  onMount(() => {
    void ctrl.loadConfig();
  });

  $effect(() => {
    if (!ctrl.hasUnsavedChanges) {
      ctrl.confirmingRefresh = false;
    }
  });

  $effect(() => {
    if (typeof window === 'undefined') return;
    const onPopState = () => ctrl.syncGroupFromUrl();
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  });

  $effect(() => {
    if (typeof window === 'undefined' || !ctrl.hasUnsavedChanges) return;
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  });
</script>

<section class="settings-root">
  <header class="settings-header">
    <h1 class="settings-title">系统设置</h1>
    <p class="settings-subtitle">配置统一写入 config.yaml，绝大多数业务项保存后即时生效。</p>

    <div class="settings-header-actions">
      {#if ctrl.confirmingRefresh}
        <div class="refresh-confirm" role="alert">
          <span class="refresh-confirm-text">有未保存更改，刷新将覆盖当前草稿</span>
          <button
            type="button"
            class="btn btn-danger-ghost btn-sm"
            disabled={ctrl.loading || ctrl.anySaving}
            onclick={() => void ctrl.loadConfig()}
          >
            确认刷新
          </button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={ctrl.loading}
            onclick={() => (ctrl.confirmingRefresh = false)}
          >
            取消
          </button>
        </div>
      {:else}
        <button
          type="button"
          class="btn btn-ghost"
          disabled={ctrl.loading || ctrl.anySaving}
          aria-busy={ctrl.refreshing || undefined}
          onclick={ctrl.handleRefreshClick}
        >
          <RefreshCw size={15} class={ctrl.refreshing ? 'refresh-spin' : ''} />
          <span>{ctrl.refreshing ? '刷新中...' : '刷新配置'}</span>
        </button>
      {/if}
    </div>
  </header>

  {#if ctrl.loadError && ctrl.config}
    <div class="banner banner-error settings-error-banner" role="alert">
      <AlertTriangle size={18} />
      <div class="banner-content">
        <strong>无法读取配置：{ctrl.loadError}</strong>
      </div>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={ctrl.loading}
        onclick={() => void ctrl.loadConfig()}
      >
        重试
      </button>
    </div>
  {/if}

  {#if ctrl.loading && !ctrl.config}
    <div class="loading-shell">
      <div class="s-surface">
        <div class="s-surface-body">
          <Skeleton width="65%" height="1.5rem" />
        </div>
      </div>
      <div class="settings-shell">
        <div class="loading-sidebar">
          <Skeleton width="100%" height="3.25rem" />
          <Skeleton width="100%" height="3.25rem" />
          <Skeleton width="100%" height="3.25rem" />
          <Skeleton width="100%" height="3.25rem" />
          <Skeleton width="100%" height="3.25rem" />
        </div>
        <div class="loading-workspace s-surface">
          <div class="s-surface-body">
            <Skeleton width="35%" height="1.5rem" />
            <Skeleton width="100%" height="2.5rem" />
            <Skeleton width="100%" height="2.5rem" />
            <Skeleton width="80%" height="2.5rem" />
          </div>
        </div>
      </div>
    </div>
  {:else if ctrl.loadError && !ctrl.config}
    <ErrorState
      title="无法读取配置"
      message={ctrl.loadError}
      retrying={ctrl.loading}
      onRetry={() => void ctrl.loadConfig()}
    />
  {:else if ctrl.config}
    <SettingsReadinessBar
      items={ctrl.readinessItems}
      authAlert={ctrl.authAttentionBanner}
      pendingRestartLabels={ctrl.pendingRestartLabels}
      activeGroup={ctrl.activeGroup}
      activeDriveModal={ctrl.activeDriveModal}
      onNavigate={(group, anchorId, driveTarget) =>
        void ctrl.selectGroup(group, anchorId, driveTarget)}
    />

    <div class="settings-shell">
      <SettingsSidebar
        activeGroup={ctrl.activeGroup}
        configPath={ctrl.config.config_path}
        consoleConfig={ctrl.config.sections.console}
        indicators={ctrl.groupIndicators}
        onSelect={(group) => void ctrl.selectGroup(group)}
      />

      <div class="settings-workspace" role="tabpanel" aria-label={ctrl.currentGroup.label}>
        <div class="workspace-head">
          <h2 class="workspace-title">{ctrl.currentGroup.label}</h2>
          <p class="workspace-desc">{ctrl.currentGroup.description}</p>
        </div>

        <div class="workspace-bands">
          {#if ctrl.activeGroup === 'drives'}
            <DrivesGroup
              bind:driveDrafts={ctrl.drafts.drives}
              activeDriveModal={ctrl.activeDriveModal}
              pendingRestartSections={ctrl.pendingRestartSections}
              dirtyMap={ctrl.dirtyMap}
              dirtyDrives={ctrl.dirtyDrives}
              savingDrives={ctrl.savingDrives}
              deletingDriveId={ctrl.deletingDriveId}
              reorderingDrives={ctrl.reorderingDrives}
              refreshing={ctrl.refreshing}
              driveErrors={ctrl.driveErrors}
              driveFieldErrors={ctrl.driveFieldErrors}
              driveAuthMap={ctrl.driveAuthMap}
              bind:createDriveDraft={ctrl.createDriveDraft}
              createDriveDirty={ctrl.createDriveDirty}
              creatingDrive={ctrl.creatingDrive}
              createDriveError={ctrl.createDriveError}
              createDriveFieldErrors={ctrl.createDriveFieldErrors}
              onOpenDriveModal={(target) => void ctrl.openDriveModal(target)}
              onCloseDriveModal={(discardDirty) => ctrl.closeDriveModal(discardDirty)}
              onOpenCreateDrive={ctrl.openCreateDrive}
              onSubmitCreateDrive={ctrl.submitCreateDrive}
              onDriveAuthAction={(driveId, action) => void ctrl.runDriveAuthAction(driveId, action)}
              onDriveQrStatus={(driveId, status, confirmed) =>
                void ctrl.handleDriveQrStatus(driveId, status, confirmed)}
              onMoveDrive={(idx, dir) => void ctrl.handleMoveDrive(idx, dir)}
              onDeleteDrive={(driveId) => void ctrl.handleDeleteDrive(driveId)}
              onSubmitDrive={(driveId, e) => void ctrl.submitDrive(driveId, e)}
              onResetDrive={ctrl.resetDrive}
            />
          {:else if ctrl.activeGroup === 'sources'}
            <SourcesGroup
              bind:drafts={ctrl.drafts}
              pendingRestartSections={ctrl.pendingRestartSections}
              dirtyMap={ctrl.dirtyMap}
              dirtySites={ctrl.dirtySites}
              saving={ctrl.saving}
              savingSites={ctrl.savingSites}
              deletingSiteId={ctrl.deletingSiteId}
              refreshing={ctrl.refreshing}
              sectionError={ctrl.sectionError}
              fieldErrors={ctrl.fieldErrors}
              siteErrors={ctrl.siteErrors}
              siteFieldErrors={ctrl.siteFieldErrors}
              bind:createSiteDraft={ctrl.createSiteDraft}
              creatingSite={ctrl.creatingSite}
              createSiteError={ctrl.createSiteError}
              createSiteFieldErrors={ctrl.createSiteFieldErrors}
              testingIntegration={ctrl.testingIntegration}
              integrationResults={ctrl.integrationResults}
              onRunTest={(target) => void ctrl.runIntegrationTest(target)}
              onRunSiteTest={(siteId) => void ctrl.runSiteTest(siteId)}
              onResetSection={ctrl.resetSection}
              onSubmitSourcesTelegram={ctrl.submitSourcesTelegram}
              onSubmitSourcesParsers={ctrl.submitSourcesParsers}
              onOpenCreateSite={ctrl.openCreateSite}
              onCancelCreateSite={ctrl.cancelCreateSite}
              onSubmitCreateSite={ctrl.submitCreateSite}
              onSubmitSite={(siteId, e) => void ctrl.submitSite(siteId, e)}
              onResetSite={ctrl.resetSite}
              onDeleteSite={(siteId) => void ctrl.handleDeleteSite(siteId)}
            />
          {:else if ctrl.activeGroup === 'notifications'}
            <NotificationsGroup
              bind:drafts={ctrl.drafts}
              pendingRestartSections={ctrl.pendingRestartSections}
              dirtyNotifications={ctrl.dirtyNotifications}
              savingNotifications={ctrl.savingNotifications}
              deletingNotificationId={ctrl.deletingNotificationId}
              refreshing={ctrl.refreshing}
              notificationErrors={ctrl.notificationErrors}
              notificationFieldErrors={ctrl.notificationFieldErrors}
              bind:createNotificationDraft={ctrl.createNotificationDraft}
              creatingNotification={ctrl.creatingNotification}
              createNotificationError={ctrl.createNotificationError}
              createNotificationFieldErrors={ctrl.createNotificationFieldErrors}
              sourceTelegramBotConfigured={ctrl.config.sections.sources.telegram.bot_token.configured}
              testingIntegration={ctrl.testingIntegration}
              integrationResults={ctrl.integrationResults}
              onRunNotificationTest={(channelId) => void ctrl.runNotificationTest(channelId)}
              onOpenCreateNotification={ctrl.openCreateNotification}
              onClearCreateNotificationErrors={ctrl.clearCreateNotificationErrors}
              onCancelCreateNotification={ctrl.cancelCreateNotification}
              onSubmitCreateNotification={ctrl.submitCreateNotification}
              onSubmitNotification={(channelId, e) => void ctrl.submitNotification(channelId, e)}
              onResetNotification={ctrl.resetNotification}
              onDeleteNotification={(channelId) => void ctrl.handleDeleteNotification(channelId)}
            />
          {:else if ctrl.activeGroup === 'metadata'}
            <MetadataGroup
              bind:drafts={ctrl.drafts}
              pendingRestartSections={ctrl.pendingRestartSections}
              dirtyMap={ctrl.dirtyMap}
              saving={ctrl.saving}
              refreshing={ctrl.refreshing}
              sectionError={ctrl.sectionError}
              fieldErrors={ctrl.fieldErrors}
              testingIntegration={ctrl.testingIntegration}
              integrationResults={ctrl.integrationResults}
              onRunTest={(target) => void ctrl.runIntegrationTest(target)}
              onResetSection={ctrl.resetSection}
              onSubmitMetadata={ctrl.submitMetadata}
            />
          {:else}
            <MediaGroup
              config={ctrl.config}
              bind:drafts={ctrl.drafts}
              pendingRestartSections={ctrl.pendingRestartSections}
              dirtyMap={ctrl.dirtyMap}
              saving={ctrl.saving}
              refreshing={ctrl.refreshing}
              sectionError={ctrl.sectionError}
              fieldErrors={ctrl.fieldErrors}
              testingIntegration={ctrl.testingIntegration}
              integrationResults={ctrl.integrationResults}
              onRunTest={(target) => void ctrl.runIntegrationTest(target)}
              onResetSection={ctrl.resetSection}
              onSubmitMediaLocal={ctrl.submitMediaLocal}
              onSubmitMediaServer={ctrl.submitMediaServer}
              onSubmitMediaEmby={ctrl.submitMediaEmby}
            />
          {/if}
        </div>
      </div>
    </div>

    <footer class="mobile-config-bar" aria-label="控制台与配置文件信息">
      <div class="mobile-config-meta">
        <div class="mobile-console-row">
          <div class="mobile-console-head">
            <span class="mobile-config-label">Web 控制台</span>
            <span class="mobile-console-state">
              {ctrl.config.sections.console.enable ? '已启用' : '未启用'} · 只读
            </span>
          </div>
          <span class="mobile-config-addr mono tabular-nums">
            {ctrl.config.sections.console.host}:{ctrl.config.sections.console.port}
          </span>
        </div>
        <div class="mobile-path-row">
          <span class="mobile-config-label">配置文件</span>
          <span class="mobile-config-path mono" title={ctrl.config.config_path}>
            {ctrl.config.config_path}
          </span>
        </div>
      </div>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        onclick={() => void ctrl.copyMobileConfigPath()}
      >
        {#if ctrl.mobilePathCopied}
          <Check size={13} />
          <span>已复制</span>
        {:else}
          <Copy size={13} />
          <span>复制路径</span>
        {/if}
      </button>
    </footer>
  {/if}
</section>

<style>
  .settings-root {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .settings-header {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-areas:
      "title actions"
      "subtitle actions";
    align-items: end;
    gap: 4px 16px;
  }

  .settings-title {
    grid-area: title;
    margin: 0;
    font-size: 22px;
    font-weight: 700;
    line-height: 1.25;
    letter-spacing: -0.02em;
    color: var(--color-bb-ink-strong);
  }

  .settings-subtitle {
    grid-area: subtitle;
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .settings-header-actions {
    grid-area: actions;
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .settings-header-actions :global(.refresh-spin) {
    animation: settings-spin 0.9s linear infinite;
  }

  @keyframes settings-spin {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }

  .refresh-confirm {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 6px 10px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-run-border);
    background: var(--color-bb-run-soft);
  }

  .refresh-confirm-text {
    font-size: 12.5px;
    color: var(--color-bb-run-text);
  }

  .settings-error-banner {
    align-items: center;
    justify-content: space-between;
  }

  .banner-content {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
  }

  .settings-shell {
    display: flex;
    align-items: flex-start;
    gap: 28px;
  }

  .settings-workspace {
    flex: 1;
    min-width: 0;
  }

  .workspace-head {
    padding-bottom: 14px;
    margin-bottom: 18px;
    border-bottom: 1px solid var(--color-bb-line);
  }

  .workspace-title {
    margin: 0;
    font-size: 17px;
    font-weight: 650;
    line-height: 1.35;
    color: var(--color-bb-ink-strong);
  }

  .workspace-desc {
    margin: 4px 0 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .workspace-bands {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .loading-shell {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .loading-sidebar {
    width: 264px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    flex-shrink: 0;
  }

  .loading-workspace {
    flex: 1;
    min-width: 0;
  }

  .mobile-config-bar {
    display: none;
  }

  @media (max-width: 768px) {
    .settings-shell {
      flex-direction: column;
      align-items: stretch;
      gap: 16px;
    }

    .loading-sidebar {
      width: 100%;
    }

    .mobile-config-bar {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      padding: 12px 14px;
      border-radius: 10px;
      border: 1px solid var(--color-bb-line);
      background: var(--color-bb-surface);
    }

    .mobile-config-meta {
      display: flex;
      flex-direction: column;
      gap: 6px;
      min-width: 0;
      flex: 1;
    }

    .mobile-console-row,
    .mobile-path-row {
      display: flex;
      flex-direction: column;
      gap: 2px;
      min-width: 0;
    }

    .mobile-console-head {
      display: flex;
      align-items: center;
      gap: 6px;
      flex-wrap: wrap;
    }

    .mobile-console-state {
      font-size: 11px;
      color: var(--color-bb-subtle);
    }

    .mobile-config-label {
      font-size: 11.5px;
      font-weight: 600;
      color: var(--color-bb-muted);
    }

    .mobile-config-addr {
      font-size: 12px;
      color: var(--color-bb-ink-strong);
    }

    .mobile-config-path {
      font-size: 12px;
      color: var(--color-bb-ink-secondary);
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  @media (max-width: 640px) {
    .settings-header {
      grid-template-areas:
        "title actions"
        "subtitle subtitle";
      align-items: center;
      gap: 6px 12px;
    }

    .settings-header-actions {
      justify-self: end;
    }
  }
</style>
