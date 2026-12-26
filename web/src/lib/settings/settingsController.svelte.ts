import { tick } from 'svelte';
import { copyToClipboard } from '../clipboard';
import {
  getConfig,
  updateConfigSection,
  type ConfigResponse,
  type ConfigSectionUpdateMap,
  type EditableConfigSection,
} from '../api';
import {
  SETTINGS_GROUPS,
  buildAllDrafts,
  buildSectionDraft,
  computeDirtySections,
  computeGroupIndicator,
  computeReadinessItems,
  createInitialDrafts,
  driveAuthSummaryBanner,
  hasAnyDirtySection,
  parseConfigApiError,
  parseSettingsGroupParam,
  pendingRestartLabel,
  saveSectionToast,
  sectionToDraftKey,
  toSecretUpdate,
  type DriveDraft,
  type DriveModalTarget,
  type GroupIndicator,
  type NotificationDraft,
  type SettingsDrafts,
  type SettingsGroupId,
  type SourceSiteDraft,
} from '../settingsState';
import { toasts } from '../toast.svelte';
import { createDrivesController } from './drivesController.svelte';
import { createIntegrationTestsController } from './integrationTestsController.svelte';
import { createNotificationsController } from './notificationsController.svelte';
import {
  readInitialUrlParams,
  resolveDriveModalFromConfig,
  writeUrlState,
} from './settingsUrl';
import { createSourceSitesController } from './sourceSitesController.svelte';
import { parseIntegerValue } from './validation';

export function createSettingsController() {
  const initialParams = readInitialUrlParams();
  let loading = $state(true);
  let loadInFlight = false;
  let loadError = $state('');
  let config = $state<ConfigResponse | null>(null);
  let activeGroup = $state<SettingsGroupId>(initialParams.section);
  let activeDriveModal = $state<DriveModalTarget | null>(
    initialParams.drive && initialParams.drive !== 'overview' ? initialParams.drive : null,
  );
  let explicitDriveParam = $state<string | null>(initialParams.drive);

  let drafts = $state<SettingsDrafts>(createInitialDrafts());
  let confirmingRefresh = $state(false);
  let mobilePathCopied = $state(false);

  let saving = $state<Partial<Record<EditableConfigSection, boolean>>>({});
  let sectionError = $state<Partial<Record<EditableConfigSection, string>>>({});
  let fieldErrors = $state<Partial<Record<EditableConfigSection, Record<string, string>>>>({});

  const refreshing = $derived(loading && config !== null);

  const drivesCtrl = createDrivesController({
    getConfig: () => config,
    setConfig: (data) => {
      config = data;
    },
    getDrivesDraft: () => drafts.drives,
    setDrivesDraft: (drives) => {
      drafts = { ...drafts, drives };
    },
    isLoading: () => loading,
    isRefreshing: () => refreshing,
    isDrivesDirty: () => Boolean(dirtyMap.drives),
    getActiveDriveModal: () => activeDriveModal,
    setActiveDriveModal: (target) => {
      activeDriveModal = target;
    },
    setActiveGroup: (group) => {
      activeGroup = group;
    },
    onCloseDriveModal: (discardDirty) => closeDriveModal(discardDirty),
  });

  const sitesCtrl = createSourceSitesController({
    getConfig: () => config,
    setConfig: (data) => {
      config = data;
    },
    getSitesDraft: () => drafts.sources_sites,
    setSitesDraft: (sources_sites) => {
      drafts = { ...drafts, sources_sites };
    },
    isLoading: () => loading,
    isRefreshing: () => refreshing,
    clearIntegrationResult: (key) => integrationsCtrl.clearIntegrationResult(key),
  });

  const notificationsCtrl = createNotificationsController({
    getConfig: () => config,
    setConfig: (data) => {
      config = data;
    },
    getNotificationsDraft: () => drafts.notifications,
    setNotificationsDraft: (notifications) => {
      drafts = { ...drafts, notifications };
    },
    isLoading: () => loading,
    isRefreshing: () => refreshing,
    clearIntegrationResult: (key) => integrationsCtrl.clearIntegrationResult(key),
  });

  const integrationsCtrl = createIntegrationTestsController({
    isLoading: () => loading,
    isSectionSaving: (section) => Boolean(saving[section]),
    isSectionDirty: (section) => Boolean(dirtyMap[section]),
    isSiteSaving: (siteId) => Boolean(sitesCtrl.savingSites[siteId]),
    isSiteDirty: (siteId) => Boolean(sitesCtrl.dirtySites[siteId]),
    isNotificationSaving: (channelId) => Boolean(notificationsCtrl.savingNotifications[channelId]),
    isNotificationDirty: (channelId) => Boolean(notificationsCtrl.dirtyNotifications[channelId]),
    getSiteDisplayName: (siteId) => sitesCtrl.siteDisplayName(siteId),
    getNotificationDisplayName: (channelId) => notificationsCtrl.notificationDisplayName(channelId),
  });

  const pendingRestartSections = $derived(config?.pending_restart_sections ?? []);
  const pendingRestartLabels = $derived(pendingRestartSections.map(pendingRestartLabel));
  const authAttentionBanner = $derived(
    config ? driveAuthSummaryBanner(config.sections.drives, drivesCtrl.driveAuthMap) : null,
  );
  const dirtyMap = $derived(
    computeDirtySections(
      config,
      drafts,
      drivesCtrl.createDriveDirty,
      sitesCtrl.createSiteDirty,
      notificationsCtrl.createNotificationDirty,
    ),
  );
  const hasUnsavedChanges = $derived(hasAnyDirtySection(dirtyMap));
  const anySaving = $derived(
    Object.values(saving).some(Boolean) ||
      drivesCtrl.isBusy ||
      sitesCtrl.isBusy ||
      notificationsCtrl.isBusy,
  );

  const readinessItems = $derived(
    config ? computeReadinessItems(config, drivesCtrl.driveAuthMap) : [],
  );
  const groupIndicators = $derived<Record<SettingsGroupId, GroupIndicator | null>>({
    drives: computeGroupIndicator('drives', config, drivesCtrl.driveAuthMap, dirtyMap),
    sources: computeGroupIndicator('sources', config, drivesCtrl.driveAuthMap, dirtyMap),
    notifications: computeGroupIndicator('notifications', config, drivesCtrl.driveAuthMap, dirtyMap),
    metadata: computeGroupIndicator('metadata', config, drivesCtrl.driveAuthMap, dirtyMap),
    media: computeGroupIndicator('media', config, drivesCtrl.driveAuthMap, dirtyMap),
  });
  const currentGroup = $derived(
    SETTINGS_GROUPS.find((g) => g.id === activeGroup) ?? SETTINGS_GROUPS[0],
  );

  function clearErrors(section: EditableConfigSection) {
    sectionError = { ...sectionError, [section]: '' };
    fieldErrors = { ...fieldErrors, [section]: {} };
  }

  function syncSectionDraft<K extends EditableConfigSection>(section: K, data: ConfigResponse) {
    const key = sectionToDraftKey(section);
    drafts = {
      ...drafts,
      [key]: buildSectionDraft(section, data),
    };
    clearErrors(section);
  }

  function syncAllDrafts(data: ConfigResponse, preserveModal = false) {
    drafts = buildAllDrafts(data);
    sectionError = {};
    fieldErrors = {};
    drivesCtrl.resetTransientState();
    sitesCtrl.resetTransientState();
    notificationsCtrl.resetTransientState();
    const preferred = explicitDriveParam ?? (preserveModal ? activeDriveModal : null);
    const target = resolveDriveModalFromConfig(data, preferred);
    if (target === 'new') {
      drivesCtrl.ensureCreateDraft(data.sections.drives);
      activeDriveModal = 'new';
    } else {
      activeDriveModal = target;
    }
    explicitDriveParam = null;
  }

  async function openDriveModal(target: DriveModalTarget) {
    activeGroup = 'drives';
    if (target === 'new' && config) {
      drivesCtrl.ensureCreateDraft(config.sections.drives, true);
    }
    activeDriveModal = target;
    writeUrlState('drives', target);
    await tick();
  }

  function closeDriveModal(discardDirty = false) {
    const current = activeDriveModal;
    if (!current) return;
    if (current === 'new') {
      if (drivesCtrl.creatingDrive) return;
      if (discardDirty) {
        drivesCtrl.discardCreateDraft();
      }
      activeDriveModal = null;
      writeUrlState(activeGroup, null);
      return;
    }
    if (drivesCtrl.savingDrives[current] || drivesCtrl.deletingDriveId === current) return;
    if (discardDirty) {
      drivesCtrl.resetDrive(current);
    }
    activeDriveModal = null;
    writeUrlState(activeGroup, null);
  }

  async function selectGroup(
    group: SettingsGroupId,
    anchorId?: string,
    driveTarget?: DriveModalTarget | null,
  ) {
    activeGroup = group;
    if (group === 'drives') {
      if (driveTarget !== undefined) {
        if (driveTarget === 'new' && config) {
          drivesCtrl.ensureCreateDraft(config.sections.drives, true);
        }
        activeDriveModal = driveTarget;
        writeUrlState(group, driveTarget);
      } else {
        writeUrlState(group, activeDriveModal);
      }
    } else {
      activeDriveModal = null;
      writeUrlState(group, null);
    }
    if (anchorId) {
      await tick();
      document.getElementById(anchorId)?.scrollIntoView?.({
        behavior: 'smooth',
        block: 'start',
      });
    }
  }

  async function loadConfig() {
    if (loadInFlight || anySaving) return;
    loadInFlight = true;
    confirmingRefresh = false;
    loading = true;
    loadError = '';
    try {
      let loadedConfig: ConfigResponse;
      try {
        loadedConfig = await getConfig();
      } catch (err) {
        const parsed = parseConfigApiError(err);
        loadError = parsed.summary;
        toasts.error(`加载配置失败: ${parsed.summary}`);
        return;
      }
      const preserveTarget = config !== null;
      await drivesCtrl.loadAllDriveAuthStatuses(loadedConfig.sections.drives);
      config = loadedConfig;
      syncAllDrafts(loadedConfig, preserveTarget);
    } finally {
      loading = false;
      loadInFlight = false;
    }
  }

  function handleRefreshClick() {
    if (loading || anySaving) return;
    if (hasUnsavedChanges) {
      confirmingRefresh = true;
      return;
    }
    void loadConfig();
  }

  async function copyMobileConfigPath() {
    if (!config) return;
    try {
      await copyToClipboard(config.config_path);
      mobilePathCopied = true;
      toasts.success('已复制配置文件路径');
      setTimeout(() => {
        mobilePathCopied = false;
      }, 2000);
    } catch {
      toasts.error('复制失败，请手动复制路径');
    }
  }

  function parseIntegerField(
    section: EditableConfigSection,
    field: string,
    raw: string | number,
    label: string,
  ): number | null {
    const res = parseIntegerValue(raw, label);
    if ('error' in res) {
      sectionError = { ...sectionError, [section]: `${field}: ${res.error}` };
      fieldErrors = { ...fieldErrors, [section]: { [field]: res.error } };
      return null;
    }
    return res.value;
  }

  async function saveSection<K extends EditableConfigSection>(
    section: K,
    label: string,
    payload: ConfigSectionUpdateMap[K],
  ) {
    if (loading || saving[section]) return;
    saving = { ...saving, [section]: true };
    clearErrors(section);
    try {
      const updated = await updateConfigSection(section, payload);
      config = updated;
      syncSectionDraft(section, updated);
      const toast = saveSectionToast(section, label, updated.pending_restart_sections);
      if (toast.kind === 'warning') {
        toasts.warning(toast.message);
      } else {
        toasts.success(toast.message);
      }
      integrationsCtrl.clearStaleIntegrationResultsForSection(section);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      sectionError = { ...sectionError, [section]: parsed.summary };
      fieldErrors = { ...fieldErrors, [section]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      saving = { ...saving, [section]: false };
    }
  }

  function resetSection(section: EditableConfigSection) {
    if (loading || !config) return;
    syncSectionDraft(section, config);
  }

  // ── Section Form Submissions ──

  function submitSourcesTelegram(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const userId = parseIntegerField(
      'sources.telegram',
      'user_id',
      drafts.sources_telegram.user_id,
      'User ID',
    );
    if (userId === null) return;
    void saveSection('sources.telegram', 'Telegram 消息源', {
      enabled: drafts.sources_telegram.enabled,
      bot_token: toSecretUpdate(drafts.sources_telegram.bot_token, true),
      user_id: userId,
      api_url: drafts.sources_telegram.api_url.trim() || null,
    });
  }

  function submitSourcesParsers(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const interval = parseIntegerField(
      'sources.parsers',
      'pan115.request_interval_ms',
      drafts.sources_parsers.request_interval_ms,
      '请求间隔',
    );
    if (interval === null) return;
    void saveSection('sources.parsers', '115 分享解析', {
      pan115: {
        request_interval_ms: interval,
      },
    });
  }

  function submitMetadata(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('metadata', '识别与元数据', {
      tmdb: {
        api_key: toSecretUpdate(drafts.metadata.tmdb_api_key, true),
      },
      llm: {
        api_key: toSecretUpdate(drafts.metadata.llm_api_key, true),
        base_url: drafts.metadata.llm_base_url,
        model: drafts.metadata.llm_model,
      },
    });
  }

  function submitMediaLocal(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('media.local', '媒体库路径', {
      local_path: drafts.media_local.local_path,
    });
  }

  function submitMediaServer(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const port = parseIntegerField('media.server', 'port', drafts.media_server.port, '端口');
    if (port === null) return;
    void saveSection('media.server', 'Media Server', {
      host: drafts.media_server.host,
      port,
      advertise_base_url: drafts.media_server.advertise_base_url.trim() || null,
      strm_path_prefix: drafts.media_server.strm_path_prefix,
    });
  }

  function submitMediaEmby(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const proxyPort = parseIntegerField(
      'media.emby',
      'proxy.port',
      drafts.media_emby.proxy_port,
      '代理端口',
    );
    if (proxyPort === null) return;
    void saveSection('media.emby', 'Emby 联动与代理', {
      server_url: drafts.media_emby.server_url.trim() || null,
      api_key: toSecretUpdate(drafts.media_emby.api_key, true),
      notify: {
        enable: drafts.media_emby.notify_enable,
        path_mapping: {
          local_prefix: drafts.media_emby.local_prefix,
          emby_prefix: drafts.media_emby.emby_prefix,
        },
      },
      proxy: {
        enable: drafts.media_emby.proxy_enable,
        host: drafts.media_emby.proxy_host,
        port: proxyPort,
      },
      webhook: {
        enable: drafts.media_emby.webhook_enable,
        token: toSecretUpdate(drafts.media_emby.webhook_token, true),
      },
    });
  }

  function syncGroupFromUrl() {
    const params = new URLSearchParams(window.location.search);
    activeGroup = parseSettingsGroupParam(params.get('section'));
    const driveParam = params.get('drive')?.trim() || null;
    if (config) {
      const target = resolveDriveModalFromConfig(config, driveParam);
      if (target === 'new') {
        drivesCtrl.ensureCreateDraft(config.sections.drives);
      }
      activeDriveModal = target;
    } else {
      explicitDriveParam = driveParam;
      activeDriveModal = driveParam && driveParam !== 'overview' ? driveParam : null;
    }
  }

  return {
    get loading() {
      return loading;
    },
    get loadError() {
      return loadError;
    },
    get config() {
      return config;
    },
    get activeGroup() {
      return activeGroup;
    },
    get activeDriveModal() {
      return activeDriveModal;
    },
    get createDriveDirty() {
      return drivesCtrl.createDriveDirty;
    },
    get drafts() {
      return drafts;
    },
    set drafts(value: SettingsDrafts) {
      drafts = value;
    },
    get confirmingRefresh() {
      return confirmingRefresh;
    },
    set confirmingRefresh(value: boolean) {
      confirmingRefresh = value;
    },
    get mobilePathCopied() {
      return mobilePathCopied;
    },
    get saving() {
      return saving;
    },
    get sectionError() {
      return sectionError;
    },
    get fieldErrors() {
      return fieldErrors;
    },
    get driveAuthMap() {
      return drivesCtrl.driveAuthMap;
    },
    get savingDrives() {
      return drivesCtrl.savingDrives;
    },
    get driveErrors() {
      return drivesCtrl.driveErrors;
    },
    get driveFieldErrors() {
      return drivesCtrl.driveFieldErrors;
    },
    get deletingDriveId() {
      return drivesCtrl.deletingDriveId;
    },
    get reorderingDrives() {
      return drivesCtrl.reorderingDrives;
    },
    get createDriveDraft() {
      return drivesCtrl.createDriveDraft;
    },
    set createDriveDraft(value: DriveDraft | null) {
      drivesCtrl.createDriveDraft = value;
    },
    get creatingDrive() {
      return drivesCtrl.creatingDrive;
    },
    get createDriveError() {
      return drivesCtrl.createDriveError;
    },
    get createDriveFieldErrors() {
      return drivesCtrl.createDriveFieldErrors;
    },
    get dirtySites() {
      return sitesCtrl.dirtySites;
    },
    get savingSites() {
      return sitesCtrl.savingSites;
    },
    get siteErrors() {
      return sitesCtrl.siteErrors;
    },
    get siteFieldErrors() {
      return sitesCtrl.siteFieldErrors;
    },
    get deletingSiteId() {
      return sitesCtrl.deletingSiteId;
    },
    get createSiteDraft() {
      return sitesCtrl.createSiteDraft;
    },
    set createSiteDraft(value: SourceSiteDraft | null) {
      sitesCtrl.createSiteDraft = value;
    },
    get createSiteDirty() {
      return sitesCtrl.createSiteDirty;
    },
    get creatingSite() {
      return sitesCtrl.creatingSite;
    },
    get createSiteError() {
      return sitesCtrl.createSiteError;
    },
    get createSiteFieldErrors() {
      return sitesCtrl.createSiteFieldErrors;
    },
    get dirtyNotifications() {
      return notificationsCtrl.dirtyNotifications;
    },
    get savingNotifications() {
      return notificationsCtrl.savingNotifications;
    },
    get notificationErrors() {
      return notificationsCtrl.notificationErrors;
    },
    get notificationFieldErrors() {
      return notificationsCtrl.notificationFieldErrors;
    },
    get deletingNotificationId() {
      return notificationsCtrl.deletingNotificationId;
    },
    get createNotificationDraft() {
      return notificationsCtrl.createNotificationDraft;
    },
    set createNotificationDraft(value: NotificationDraft | null) {
      notificationsCtrl.createNotificationDraft = value;
    },
    get createNotificationDirty() {
      return notificationsCtrl.createNotificationDirty;
    },
    get creatingNotification() {
      return notificationsCtrl.creatingNotification;
    },
    get createNotificationError() {
      return notificationsCtrl.createNotificationError;
    },
    get createNotificationFieldErrors() {
      return notificationsCtrl.createNotificationFieldErrors;
    },
    get testingIntegration() {
      return integrationsCtrl.testingIntegration;
    },
    get integrationResults() {
      return integrationsCtrl.integrationResults;
    },
    get pendingRestartSections() {
      return pendingRestartSections;
    },
    get pendingRestartLabels() {
      return pendingRestartLabels;
    },
    get authAttentionBanner() {
      return authAttentionBanner;
    },
    get dirtyDrives() {
      return drivesCtrl.dirtyDrives;
    },
    get dirtyMap() {
      return dirtyMap;
    },
    get hasUnsavedChanges() {
      return hasUnsavedChanges;
    },
    get anySaving() {
      return anySaving;
    },
    get refreshing() {
      return refreshing;
    },
    get readinessItems() {
      return readinessItems;
    },
    get groupIndicators() {
      return groupIndicators;
    },
    get currentGroup() {
      return currentGroup;
    },
    loadConfig,
    selectGroup,
    openDriveModal,
    closeDriveModal,
    handleRefreshClick,
    copyMobileConfigPath,
    handleDriveQrStatus: drivesCtrl.handleDriveQrStatus,
    runDriveAuthAction: drivesCtrl.runDriveAuthAction,
    runIntegrationTest: integrationsCtrl.runIntegrationTest,
    runSiteTest: integrationsCtrl.runSiteTest,
    runNotificationTest: integrationsCtrl.runNotificationTest,
    resetSection,
    resetDrive: drivesCtrl.resetDrive,
    submitDrive: drivesCtrl.submitDrive,
    openCreateDrive: drivesCtrl.openCreateDrive,
    cancelCreateDrive: drivesCtrl.cancelCreateDrive,
    submitCreateDrive: drivesCtrl.submitCreateDrive,
    handleDeleteDrive: drivesCtrl.handleDeleteDrive,
    handleMoveDrive: drivesCtrl.handleMoveDrive,
    resetSite: sitesCtrl.resetSite,
    submitSite: sitesCtrl.submitSite,
    openCreateSite: sitesCtrl.openCreateSite,
    cancelCreateSite: sitesCtrl.cancelCreateSite,
    submitCreateSite: sitesCtrl.submitCreateSite,
    handleDeleteSite: sitesCtrl.handleDeleteSite,
    resetNotification: notificationsCtrl.resetNotification,
    submitNotification: notificationsCtrl.submitNotification,
    openCreateNotification: notificationsCtrl.openCreateNotification,
    clearCreateNotificationErrors: notificationsCtrl.clearCreateNotificationErrors,
    cancelCreateNotification: notificationsCtrl.cancelCreateNotification,
    submitCreateNotification: notificationsCtrl.submitCreateNotification,
    handleDeleteNotification: notificationsCtrl.handleDeleteNotification,
    submitSourcesTelegram,
    submitSourcesParsers,
    submitMetadata,
    submitMediaLocal,
    submitMediaServer,
    submitMediaEmby,
    syncGroupFromUrl,
  };
}
