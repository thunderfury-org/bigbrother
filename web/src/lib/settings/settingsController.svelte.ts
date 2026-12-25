import { tick } from 'svelte';
import { copyToClipboard } from '../clipboard';
import {
  clearDriveAuthCache,
  createDrive,
  createNotification,
  createSourceSite,
  deleteDrive,
  deleteNotification,
  deleteSourceSite,
  getConfig,
  getDriveAuthStatus,
  reauthorizeDriveAuth,
  reorderDrives,
  testDriveAuth,
  testIntegrationConnection,
  testNotificationConnection,
  testSourceSiteConnection,
  updateConfigSection,
  updateDrive,
  updateNotification,
  updateSourceSite,
  type BuiltinIntegrationTestTarget,
  type ConfigResponse,
  type ConfigSectionUpdateMap,
  type DriveAuthStatus,
  type DriveConfigView,
  type EditableConfigSection,
  type IntegrationCheckResult,
  type IntegrationTestTarget,
} from '../api';
import {
  SETTINGS_GROUPS,
  buildAllDrafts,
  buildDrivePatchFromDraft,
  buildNotificationPatchFromDraft,
  buildSectionDraft,
  buildSitePatchFromDraft,
  computeDirtyDrives,
  computeDirtyNotifications,
  computeDirtySections,
  computeDirtySourceSites,
  computeGroupIndicator,
  computeReadinessItems,
  createEmptyDriveDraft,
  createEmptyNotificationDraft,
  createEmptySiteDraft,
  createInitialDrafts,
  driveAuthSummaryBanner,
  driveDraftFromView,
  hasAnyDirtySection,
  integrationDisplayName,
  isCreateDriveDraftDirty,
  isCreateNotificationDraftDirty,
  isCreateSiteDraftDirty,
  moveDriveOrder,
  notificationDraftFromView,
  parseConfigApiError,
  parseDriveAuthApiError,
  parseIntegrationCheckError,
  parseSettingsGroupParam,
  pendingRestartLabel,
  saveSectionToast,
  sectionToDraftKey,
  sortDrivesForDisplay,
  sourceSiteDraftFromView,
  toSecretUpdate,
  validateNewDriveId,
  validateNewNotificationId,
  validateNewSiteId,
  validateNotificationDraftClient,
  type DriveAuthMap,
  type DriveAuthSlot,
  type DriveDraft,
  type DriveModalTarget,
  type GroupIndicator,
  type NotificationDraft,
  type SettingsDrafts,
  type SettingsGroupId,
  type SourceSiteDraft,
} from '../settingsState';
import { toasts } from '../toast.svelte';

function readInitialUrlParams(): { section: SettingsGroupId; drive: string | null } {
  if (typeof window === 'undefined') {
    return { section: 'drives', drive: null };
  }
  const params = new URLSearchParams(window.location.search);
  return {
    section: parseSettingsGroupParam(params.get('section')),
    drive: params.get('drive')?.trim() || null,
  };
}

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

  let driveAuthMap = $state<DriveAuthMap>({});
  let savingDrives = $state<Record<string, boolean>>({});
  let driveErrors = $state<Record<string, string>>({});
  let driveFieldErrors = $state<Record<string, Record<string, string>>>({});
  let deletingDriveId = $state<string | null>(null);
  let reorderingDrives = $state(false);

  let createDriveDraft = $state<DriveDraft | null>(null);
  let creatingDrive = $state(false);
  let createDriveError = $state('');
  let createDriveFieldErrors = $state<Record<string, string>>({});

  let savingSites = $state<Record<string, boolean>>({});
  let siteErrors = $state<Record<string, string>>({});
  let siteFieldErrors = $state<Record<string, Record<string, string>>>({});
  let deletingSiteId = $state<string | null>(null);
  let createSiteDraft = $state<SourceSiteDraft | null>(null);
  let creatingSite = $state(false);
  let createSiteError = $state('');
  let createSiteFieldErrors = $state<Record<string, string>>({});

  let savingNotifications = $state<Record<string, boolean>>({});
  let notificationErrors = $state<Record<string, string>>({});
  let notificationFieldErrors = $state<Record<string, Record<string, string>>>({});
  let deletingNotificationId = $state<string | null>(null);
  let createNotificationDraft = $state<NotificationDraft | null>(null);
  let creatingNotification = $state(false);
  let createNotificationError = $state('');
  let createNotificationFieldErrors = $state<Record<string, string>>({});

  let testingIntegration = $state<Partial<Record<IntegrationTestTarget, boolean>>>({});
  let integrationResults = $state<Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>>({});

  const pendingRestartSections = $derived(config?.pending_restart_sections ?? []);
  const pendingRestartLabels = $derived(pendingRestartSections.map(pendingRestartLabel));
  const authAttentionBanner = $derived(
    config ? driveAuthSummaryBanner(config.sections.drives, driveAuthMap) : null,
  );
  const dirtyDrives = $derived(computeDirtyDrives(config, drafts.drives));
  const createDriveDirty = $derived(
    createDriveDraft !== null && isCreateDriveDraftDirty(createDriveDraft),
  );
  const dirtySites = $derived(computeDirtySourceSites(config, drafts.sources_sites));
  const createSiteDirty = $derived(
    createSiteDraft !== null && isCreateSiteDraftDirty(createSiteDraft),
  );
  const dirtyNotifications = $derived(computeDirtyNotifications(config, drafts.notifications));
  const createNotificationDirty = $derived(
    createNotificationDraft !== null && isCreateNotificationDraftDirty(createNotificationDraft),
  );
  const dirtyMap = $derived(
    computeDirtySections(
      config,
      drafts,
      createDriveDirty,
      createSiteDirty,
      createNotificationDirty,
    ),
  );
  const hasUnsavedChanges = $derived(hasAnyDirtySection(dirtyMap));
  const anySaving = $derived(
    Object.values(saving).some(Boolean) ||
      Object.values(savingDrives).some(Boolean) ||
      Object.values(savingSites).some(Boolean) ||
      Object.values(savingNotifications).some(Boolean) ||
      creatingDrive ||
      creatingSite ||
      creatingNotification ||
      reorderingDrives ||
      deletingDriveId !== null ||
      deletingSiteId !== null ||
      deletingNotificationId !== null,
  );
  const refreshing = $derived(loading && config !== null);

  const readinessItems = $derived(config ? computeReadinessItems(config, driveAuthMap) : []);
  const groupIndicators = $derived<Record<SettingsGroupId, GroupIndicator | null>>({
    drives: computeGroupIndicator('drives', config, driveAuthMap, dirtyMap),
    sources: computeGroupIndicator('sources', config, driveAuthMap, dirtyMap),
    notifications: computeGroupIndicator('notifications', config, driveAuthMap, dirtyMap),
    metadata: computeGroupIndicator('metadata', config, driveAuthMap, dirtyMap),
    media: computeGroupIndicator('media', config, driveAuthMap, dirtyMap),
  });
  const currentGroup = $derived(
    SETTINGS_GROUPS.find((g) => g.id === activeGroup) ?? SETTINGS_GROUPS[0],
  );

  function clearErrors(section: EditableConfigSection) {
    sectionError = { ...sectionError, [section]: '' };
    fieldErrors = { ...fieldErrors, [section]: {} };
  }

  function clearDriveErrors(driveId: string) {
    const nextErr = { ...driveErrors };
    delete nextErr[driveId];
    driveErrors = nextErr;
    const nextField = { ...driveFieldErrors };
    delete nextField[driveId];
    driveFieldErrors = nextField;
  }

  function clearSiteErrors(siteId: string) {
    const nextErr = { ...siteErrors };
    delete nextErr[siteId];
    siteErrors = nextErr;
    const nextField = { ...siteFieldErrors };
    delete nextField[siteId];
    siteFieldErrors = nextField;
  }

  function clearNotificationErrors(channelId: string) {
    const nextErr = { ...notificationErrors };
    delete nextErr[channelId];
    notificationErrors = nextErr;
    const nextField = { ...notificationFieldErrors };
    delete nextField[channelId];
    notificationFieldErrors = nextField;
  }

  function syncSectionDraft<K extends EditableConfigSection>(section: K, data: ConfigResponse) {
    const key = sectionToDraftKey(section);
    drafts = {
      ...drafts,
      [key]: buildSectionDraft(section, data),
    };
    clearErrors(section);
  }

  function syncDrivesFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentDirty = preserveOtherDirty ? computeDirtyDrives(config, drafts.drives) : {};
    const existingDraftById = new Map(drafts.drives.map((d) => [d.drive_id, d]));
    const serverDrives = sortDrivesForDisplay(data.sections.drives);
    const merged = serverDrives.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return driveDraftFromView(view);
    });
    drafts = {
      ...drafts,
      drives: merged,
    };
  }

  function syncSitesFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentDirty = preserveOtherDirty
      ? computeDirtySourceSites(config, drafts.sources_sites)
      : {};
    const existingDraftById = new Map(drafts.sources_sites.map((s) => [s.site_id, s]));
    const merged = data.sections.sources.sites.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return sourceSiteDraftFromView(view);
    });
    drafts = {
      ...drafts,
      sources_sites: merged,
    };
  }

  function syncNotificationsFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentDirty = preserveOtherDirty
      ? computeDirtyNotifications(config, drafts.notifications)
      : {};
    const existingDraftById = new Map(drafts.notifications.map((c) => [c.channel_id, c]));
    const merged = data.sections.notifications.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return notificationDraftFromView(view);
    });
    drafts = {
      ...drafts,
      notifications: merged,
    };
  }

  function writeUrlState(group: SettingsGroupId, driveModal: DriveModalTarget | null) {
    if (typeof window === 'undefined') return;
    const url = new URL(window.location.href);
    if (group === 'drives') {
      url.searchParams.delete('section');
    } else {
      url.searchParams.set('section', group);
    }
    if (group === 'drives' && driveModal) {
      url.searchParams.set('drive', driveModal);
    } else {
      url.searchParams.delete('drive');
    }
    window.history.replaceState(
      window.history.state,
      '',
      `${url.pathname}${url.search}${url.hash}`,
    );
  }

  function resolveDriveModalFromConfig(
    data: ConfigResponse,
    preferred: string | null,
  ): DriveModalTarget | null {
    if (!preferred || preferred === 'overview') return null;
    if (preferred === 'new') return 'new';
    if (data.sections.drives.some((d) => d.id === preferred)) {
      return preferred;
    }
    return null;
  }

  function syncAllDrafts(data: ConfigResponse, preserveModal = false) {
    drafts = buildAllDrafts(data);
    sectionError = {};
    fieldErrors = {};
    driveErrors = {};
    driveFieldErrors = {};
    createDriveDraft = null;
    createDriveError = '';
    createDriveFieldErrors = {};
    siteErrors = {};
    siteFieldErrors = {};
    createSiteDraft = null;
    createSiteError = '';
    createSiteFieldErrors = {};
    notificationErrors = {};
    notificationFieldErrors = {};
    createNotificationDraft = null;
    createNotificationError = '';
    createNotificationFieldErrors = {};
    const preferred = explicitDriveParam ?? (preserveModal ? activeDriveModal : null);
    const target = resolveDriveModalFromConfig(data, preferred);
    if (target === 'new') {
      createDriveDraft = createEmptyDriveDraft('pan123', data.sections.drives);
      activeDriveModal = 'new';
    } else {
      activeDriveModal = target;
    }
    explicitDriveParam = null;
  }

  async function openDriveModal(target: DriveModalTarget) {
    activeGroup = 'drives';
    if (target === 'new') {
      if (!createDriveDraft && config) {
        createDriveDraft = createEmptyDriveDraft('pan123', config.sections.drives);
        createDriveError = '';
        createDriveFieldErrors = {};
      }
    }
    activeDriveModal = target;
    writeUrlState('drives', target);
    await tick();
  }

  function closeDriveModal(discardDirty = false) {
    const current = activeDriveModal;
    if (!current) return;
    if (current === 'new') {
      if (creatingDrive) return;
      if (discardDirty) {
        createDriveDraft = null;
        createDriveError = '';
        createDriveFieldErrors = {};
      }
      activeDriveModal = null;
      writeUrlState(activeGroup, null);
      return;
    }
    if (savingDrives[current] || deletingDriveId === current) return;
    if (discardDirty) {
      resetDrive(current);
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
        if (driveTarget === 'new' && !createDriveDraft && config) {
          createDriveDraft = createEmptyDriveDraft('pan123', config.sections.drives);
          createDriveError = '';
          createDriveFieldErrors = {};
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

  async function fetchDriveAuthSlot(
    driveId: string,
    existing?: DriveAuthSlot,
  ): Promise<DriveAuthSlot> {
    try {
      const status = await getDriveAuthStatus(driveId);
      return {
        loading: false,
        status,
        error: '',
        unsupported: false,
        busyAction: existing?.busyAction ?? null,
      };
    } catch (err) {
      const parsed = parseDriveAuthApiError(err);
      return {
        loading: false,
        status: parsed.driveAuth ?? existing?.status ?? null,
        error: parsed.unsupported ? '' : parsed.message,
        unsupported: parsed.unsupported,
        busyAction: existing?.busyAction ?? null,
      };
    }
  }

  async function loadAllDriveAuthStatuses(drives: readonly DriveConfigView[]) {
    const entries = await Promise.all(
      drives.map(async (drive) => [drive.id, await fetchDriveAuthSlot(drive.id)] as const),
    );
    driveAuthMap = Object.fromEntries(entries);
  }

  async function loadSingleDriveAuthStatus(driveId: string) {
    const prev = driveAuthMap[driveId];
    driveAuthMap = {
      ...driveAuthMap,
      [driveId]: {
        loading: true,
        status: prev?.status ?? null,
        error: '',
        unsupported: prev?.unsupported ?? false,
        busyAction: prev?.busyAction ?? null,
      },
    };
    const next = await fetchDriveAuthSlot(driveId, prev);
    driveAuthMap = {
      ...driveAuthMap,
      [driveId]: next,
    };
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
      await loadAllDriveAuthStatuses(loadedConfig.sections.drives);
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

  function driveDisplayName(driveId: string): string {
    const found = config?.sections.drives.find((d) => d.id === driveId);
    return found?.name || driveId;
  }

  function siteDisplayName(siteId: string): string {
    const found = config?.sections.sources.sites.find((s) => s.id === siteId);
    return found?.name || siteId;
  }

  function notificationDisplayName(channelId: string): string {
    const found = config?.sections.notifications.find((c) => c.id === channelId);
    return found?.name || channelId;
  }

  async function handleDriveQrStatus(
    driveId: string,
    status: DriveAuthStatus | null,
    confirmed: boolean,
  ) {
    const label = driveDisplayName(driveId);
    if (status) {
      driveAuthMap = {
        ...driveAuthMap,
        [driveId]: {
          loading: false,
          status,
          error: '',
          unsupported: false,
          busyAction: null,
        },
      };
    } else if (confirmed) {
      await loadSingleDriveAuthStatus(driveId);
    }
    if (confirmed) {
      toasts.success(`${label} 扫码授权成功`);
    }
  }

  async function runDriveAuthAction(driveId: string, action: 'test' | 'reauthorize' | 'clear') {
    const slot = driveAuthMap[driveId];
    if (loading || slot?.busyAction || slot?.loading || slot?.unsupported) return;
    if (action !== 'clear' && dirtyDrives[driveId]) return;

    driveAuthMap = {
      ...driveAuthMap,
      [driveId]: {
        loading: false,
        status: slot?.status ?? null,
        error: '',
        unsupported: false,
        busyAction: action,
      },
    };

    const label = driveDisplayName(driveId);
    try {
      let next: DriveAuthStatus;
      if (action === 'test') {
        next = await testDriveAuth(driveId);
        toasts.success(next.last_check?.message || `${label} 连接测试通过`);
      } else if (action === 'reauthorize') {
        next = await reauthorizeDriveAuth(driveId);
        toasts.success(next.last_check?.message || `${label} 重新授权成功`);
      } else {
        next = await clearDriveAuthCache(driveId);
        toasts.success(`已清除「${label}」令牌与目录缓存（账号凭据已保留）`);
      }
      driveAuthMap = {
        ...driveAuthMap,
        [driveId]: {
          loading: false,
          status: next,
          error: '',
          unsupported: false,
          busyAction: null,
        },
      };
    } catch (err) {
      const parsed = parseDriveAuthApiError(err);
      driveAuthMap = {
        ...driveAuthMap,
        [driveId]: {
          loading: false,
          status: parsed.driveAuth ?? slot?.status ?? null,
          error: parsed.unsupported ? '' : parsed.message,
          unsupported: parsed.unsupported,
          busyAction: null,
        },
      };
      const actionLabel =
        action === 'test'
          ? '测试连接失败'
          : action === 'reauthorize'
            ? '重新授权失败'
            : '清除缓存失败';
      toasts.error(`${label} ${actionLabel}: ${parsed.message}`);
    }
  }

  function parseIntegerValue(
    raw: string | number,
    label: string,
  ): { value: number } | { error: string } {
    const trimmed = String(raw).trim();
    if (!/^-?\d+$/.test(trimmed)) {
      return { error: `${label}必须是整数` };
    }
    const parsed = Number(trimmed);
    if (!Number.isSafeInteger(parsed)) {
      return { error: `${label}数值超出安全整数范围` };
    }
    return { value: parsed };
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

  function clearStaleIntegrationResultsForSection(section: EditableConfigSection) {
    const nextResults = { ...integrationResults };
    let changed = false;
    if (section === 'sources.telegram' && nextResults['sources.telegram']) {
      delete nextResults['sources.telegram'];
      changed = true;
    } else if (section === 'metadata') {
      if (nextResults.tmdb) {
        delete nextResults.tmdb;
        changed = true;
      }
      if (nextResults.llm) {
        delete nextResults.llm;
        changed = true;
      }
    } else if (section === 'media.emby' && nextResults.emby) {
      delete nextResults.emby;
      changed = true;
    }
    if (changed) {
      integrationResults = nextResults;
    }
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
      clearStaleIntegrationResultsForSection(section);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      sectionError = { ...sectionError, [section]: parsed.summary };
      fieldErrors = { ...fieldErrors, [section]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      saving = { ...saving, [section]: false };
    }
  }

  function builtinTargetSection(target: BuiltinIntegrationTestTarget): EditableConfigSection {
    switch (target) {
      case 'sources.telegram':
        return 'sources.telegram';
      case 'tmdb':
      case 'llm':
        return 'metadata';
      case 'emby':
        return 'media.emby';
    }
  }

  async function runIntegrationTest(target: BuiltinIntegrationTestTarget) {
    const section = builtinTargetSection(target);
    if (loading || testingIntegration[target] || saving[section] || dirtyMap[section]) return;
    testingIntegration = { ...testingIntegration, [target]: true };
    const label = integrationDisplayName(target);
    try {
      const result = await testIntegrationConnection(target);
      integrationResults = { ...integrationResults, [target]: result };
      toasts.success(result.message || `${label} 连接测试通过`);
    } catch (err) {
      const parsed = parseIntegrationCheckError(err);
      const fallbackResult: IntegrationCheckResult = parsed.result ?? {
        target,
        ok: false,
        checked_at: new Date().toISOString(),
        message: '连接测试失败',
        details: null,
        error: parsed.message,
      };
      integrationResults = { ...integrationResults, [target]: fallbackResult };
      toasts.error(`${label} 测试失败: ${parsed.message}`);
    } finally {
      testingIntegration = { ...testingIntegration, [target]: false };
    }
  }

  async function runSiteTest(siteId: string) {
    const key: IntegrationTestTarget = `site:${siteId}`;
    if (loading || testingIntegration[key] || savingSites[siteId] || dirtySites[siteId]) return;
    testingIntegration = { ...testingIntegration, [key]: true };
    const label = siteDisplayName(siteId);
    try {
      const result = await testSourceSiteConnection(siteId);
      integrationResults = { ...integrationResults, [key]: result };
      toasts.success(result.message || `${label} 连接测试通过`);
    } catch (err) {
      const parsed = parseIntegrationCheckError(err);
      const fallbackResult: IntegrationCheckResult = parsed.result ?? {
        target: key,
        ok: false,
        checked_at: new Date().toISOString(),
        message: '连接测试失败',
        details: null,
        error: parsed.message,
      };
      integrationResults = { ...integrationResults, [key]: fallbackResult };
      toasts.error(`${label} 测试失败: ${parsed.message}`);
    } finally {
      testingIntegration = { ...testingIntegration, [key]: false };
    }
  }

  async function runNotificationTest(channelId: string) {
    const key: IntegrationTestTarget = `notification:${channelId}`;
    if (
      loading ||
      testingIntegration[key] ||
      savingNotifications[channelId] ||
      dirtyNotifications[channelId]
    ) {
      return;
    }
    testingIntegration = { ...testingIntegration, [key]: true };
    const label = notificationDisplayName(channelId);
    try {
      const result = await testNotificationConnection(channelId);
      integrationResults = { ...integrationResults, [key]: result };
      toasts.success(result.message || `${label} 连接测试通过`);
    } catch (err) {
      const parsed = parseIntegrationCheckError(err);
      const fallbackResult: IntegrationCheckResult = parsed.result ?? {
        target: key,
        ok: false,
        checked_at: new Date().toISOString(),
        message: '连接测试失败',
        details: null,
        error: parsed.message,
      };
      integrationResults = { ...integrationResults, [key]: fallbackResult };
      toasts.error(`${label} 测试失败: ${parsed.message}`);
    } finally {
      testingIntegration = { ...testingIntegration, [key]: false };
    }
  }

  function resetSection(section: EditableConfigSection) {
    if (loading || !config) return;
    syncSectionDraft(section, config);
  }

  function resetDrive(driveId: string) {
    if (loading || !config) return;
    const serverDrive = config.sections.drives.find((d) => d.id === driveId);
    if (!serverDrive) return;
    drafts = {
      ...drafts,
      drives: drafts.drives.map((d) => (d.drive_id === driveId ? driveDraftFromView(serverDrive) : d)),
    };
    clearDriveErrors(driveId);
  }

  async function submitDrive(driveId: string, event: SubmitEvent) {
    event.preventDefault();
    if (loading || savingDrives[driveId] || reorderingDrives || deletingDriveId) return;
    const draft = drafts.drives.find((d) => d.drive_id === driveId);
    if (!draft) return;

    const priorityRes = parseIntegerValue(draft.priority, '优先级');
    if ('error' in priorityRes) {
      driveErrors = { ...driveErrors, [driveId]: priorityRes.error };
      driveFieldErrors = { ...driveFieldErrors, [driveId]: { priority: priorityRes.error } };
      return;
    }

    const label = draft.name.trim() || driveId;
    const payload = buildDrivePatchFromDraft(draft, false, priorityRes.value);
    savingDrives = { ...savingDrives, [driveId]: true };
    clearDriveErrors(driveId);
    let saved = false;
    try {
      const updated = await updateDrive(driveId, payload);
      config = updated;
      syncDrivesFromConfig(updated, true);
      if (activeDriveModal === driveId) {
        activeDriveModal = null;
        writeUrlState('drives', null);
      }
      const toast = saveSectionToast('drives', label, updated.pending_restart_sections);
      if (toast.kind === 'warning') {
        toasts.warning(toast.message);
      } else {
        toasts.success(toast.message);
      }
      saved = true;
    } catch (err) {
      const parsed = parseConfigApiError(err);
      driveErrors = { ...driveErrors, [driveId]: parsed.summary };
      driveFieldErrors = { ...driveFieldErrors, [driveId]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      const nextSaving = { ...savingDrives };
      delete nextSaving[driveId];
      savingDrives = nextSaving;
    }
    if (saved) {
      await loadSingleDriveAuthStatus(driveId);
    }
  }

  function openCreateDrive() {
    if (loading || refreshing || reorderingDrives) return;
    const existing = config?.sections.drives ?? [];
    createDriveDraft = createEmptyDriveDraft('pan123', existing);
    createDriveError = '';
    createDriveFieldErrors = {};
    activeGroup = 'drives';
    activeDriveModal = 'new';
    writeUrlState('drives', 'new');
  }

  function cancelCreateDrive() {
    if (creatingDrive) return;
    closeDriveModal(true);
  }

  async function submitCreateDrive(event: SubmitEvent) {
    event.preventDefault();
    if (!createDriveDraft || loading || creatingDrive) return;
    const draft = createDriveDraft;
    const existingIds = config?.sections.drives.map((d) => d.id) ?? [];
    const idError = validateNewDriveId(draft.drive_id, existingIds);
    const priorityRes = parseIntegerValue(draft.priority, '优先级');
    if (idError || 'error' in priorityRes) {
      const nextFields: Record<string, string> = {};
      if (idError) nextFields.id = idError;
      if ('error' in priorityRes) nextFields.priority = priorityRes.error;
      createDriveFieldErrors = nextFields;
      createDriveError = idError || ('error' in priorityRes ? priorityRes.error : '');
      return;
    }

    const createdId = draft.drive_id.trim();
    const label = draft.name.trim() || createdId;
    const payload = buildDrivePatchFromDraft(draft, true, priorityRes.value);
    creatingDrive = true;
    createDriveError = '';
    createDriveFieldErrors = {};
    let created = false;
    try {
      const updated = await createDrive(payload);
      config = updated;
      createDriveDraft = null;
      syncDrivesFromConfig(updated, true);
      activeGroup = 'drives';
      activeDriveModal = null;
      writeUrlState('drives', null);
      toasts.success(`已添加网盘「${label}」，已立即生效`);
      created = true;
    } catch (err) {
      const parsed = parseConfigApiError(err);
      createDriveError = parsed.summary;
      createDriveFieldErrors = parsed.fieldErrors;
      toasts.error(`添加网盘失败: ${parsed.summary}`);
    } finally {
      creatingDrive = false;
    }
    if (created) {
      await loadSingleDriveAuthStatus(createdId);
    }
  }

  async function handleDeleteDrive(driveId: string) {
    if (loading || deletingDriveId || reorderingDrives || savingDrives[driveId]) return;
    const label = driveDisplayName(driveId);
    deletingDriveId = driveId;
    clearDriveErrors(driveId);
    try {
      const updated = await deleteDrive(driveId);
      config = updated;
      const nextAuth = { ...driveAuthMap };
      delete nextAuth[driveId];
      driveAuthMap = nextAuth;
      syncDrivesFromConfig(updated, true);
      if (activeDriveModal === driveId) {
        activeDriveModal = null;
        writeUrlState('drives', null);
      }
      toasts.success(`已删除网盘「${label}」`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      driveErrors = { ...driveErrors, [driveId]: parsed.summary };
      toasts.error(`删除「${label}」失败: ${parsed.summary}`);
    } finally {
      deletingDriveId = null;
    }
  }

  async function handleMoveDrive(index: number, direction: 'up' | 'down') {
    if (loading || reorderingDrives || dirtyMap.drives || !config) return;
    const orderedIds = drafts.drives.map((d) => d.drive_id);
    const nextIds = moveDriveOrder(orderedIds, index, direction);
    if (!nextIds) return;
    reorderingDrives = true;
    try {
      const updated = await reorderDrives(nextIds);
      config = updated;
      syncDrivesFromConfig(updated, false);
      toasts.success('已更新网盘优先级顺序');
    } catch (err) {
      const parsed = parseConfigApiError(err);
      toasts.error(`调整排序失败: ${parsed.summary}`);
    } finally {
      reorderingDrives = false;
    }
  }

  // ── Source Sites CRUD ──

  function resetSite(siteId: string) {
    if (loading || !config) return;
    const serverSite = config.sections.sources.sites.find((s) => s.id === siteId);
    if (!serverSite) return;
    drafts = {
      ...drafts,
      sources_sites: drafts.sources_sites.map((s) =>
        s.site_id === siteId ? sourceSiteDraftFromView(serverSite) : s,
      ),
    };
    clearSiteErrors(siteId);
  }

  async function submitSite(siteId: string, event: SubmitEvent) {
    event.preventDefault();
    if (loading || savingSites[siteId] || deletingSiteId) return;
    const draft = drafts.sources_sites.find((s) => s.site_id === siteId);
    if (!draft) return;

    const label = draft.name.trim() || siteId;
    const payload = buildSitePatchFromDraft(draft, false);
    savingSites = { ...savingSites, [siteId]: true };
    clearSiteErrors(siteId);
    try {
      const updated = await updateSourceSite(siteId, payload);
      config = updated;
      syncSitesFromConfig(updated, true);
      const resultKey: IntegrationTestTarget = `site:${siteId}`;
      if (integrationResults[resultKey]) {
        const nextResults = { ...integrationResults };
        delete nextResults[resultKey];
        integrationResults = nextResults;
      }
      toasts.success(`已保存「${label}」配置，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      siteErrors = { ...siteErrors, [siteId]: parsed.summary };
      siteFieldErrors = { ...siteFieldErrors, [siteId]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      const nextSaving = { ...savingSites };
      delete nextSaving[siteId];
      savingSites = nextSaving;
    }
  }

  function openCreateSite() {
    if (loading || refreshing || creatingSite) return;
    const existing = config?.sections.sources.sites ?? [];
    createSiteDraft = createEmptySiteDraft('pan1', existing);
    createSiteError = '';
    createSiteFieldErrors = {};
  }

  function cancelCreateSite() {
    if (creatingSite) return;
    createSiteDraft = null;
    createSiteError = '';
    createSiteFieldErrors = {};
  }

  async function submitCreateSite(event: SubmitEvent) {
    event.preventDefault();
    if (!createSiteDraft || loading || creatingSite) return;
    const draft = createSiteDraft;
    const existingIds = config?.sections.sources.sites.map((s) => s.id) ?? [];
    const idError = validateNewSiteId(draft.site_id, existingIds);
    if (idError) {
      createSiteFieldErrors = { id: idError };
      createSiteError = idError;
      return;
    }

    const label = draft.name.trim() || draft.site_id.trim();
    const payload = buildSitePatchFromDraft(draft, true);
    creatingSite = true;
    createSiteError = '';
    createSiteFieldErrors = {};
    try {
      const updated = await createSourceSite(payload);
      config = updated;
      createSiteDraft = null;
      syncSitesFromConfig(updated, true);
      toasts.success(`已添加分享站点「${label}」，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      createSiteError = parsed.summary;
      createSiteFieldErrors = parsed.fieldErrors;
      toasts.error(`添加分享站点失败: ${parsed.summary}`);
    } finally {
      creatingSite = false;
    }
  }

  async function handleDeleteSite(siteId: string) {
    if (loading || deletingSiteId || savingSites[siteId]) return;
    const label = siteDisplayName(siteId);
    deletingSiteId = siteId;
    clearSiteErrors(siteId);
    try {
      const updated = await deleteSourceSite(siteId);
      config = updated;
      syncSitesFromConfig(updated, true);
      const resultKey: IntegrationTestTarget = `site:${siteId}`;
      if (integrationResults[resultKey]) {
        const nextResults = { ...integrationResults };
        delete nextResults[resultKey];
        integrationResults = nextResults;
      }
      toasts.success(`已删除分享站点「${label}」`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      siteErrors = { ...siteErrors, [siteId]: parsed.summary };
      toasts.error(`删除「${label}」失败: ${parsed.summary}`);
    } finally {
      deletingSiteId = null;
    }
  }

  // ── Notification Channels CRUD ──

  function resetNotification(channelId: string) {
    if (loading || !config) return;
    const serverChannel = config.sections.notifications.find((c) => c.id === channelId);
    if (!serverChannel) return;
    drafts = {
      ...drafts,
      notifications: drafts.notifications.map((c) =>
        c.channel_id === channelId ? notificationDraftFromView(serverChannel) : c,
      ),
    };
    clearNotificationErrors(channelId);
  }

  async function submitNotification(channelId: string, event: SubmitEvent) {
    event.preventDefault();
    if (loading || savingNotifications[channelId] || deletingNotificationId) return;
    const draft = drafts.notifications.find((c) => c.channel_id === channelId);
    if (!draft) return;

    const validation = validateNotificationDraftClient(draft);
    const errorMessages = Object.values(validation.fieldErrors);
    if (errorMessages.length > 0) {
      notificationErrors = { ...notificationErrors, [channelId]: errorMessages.join('；') };
      notificationFieldErrors = {
        ...notificationFieldErrors,
        [channelId]: validation.fieldErrors,
      };
      return;
    }

    const label = draft.name.trim() || channelId;
    const payload = buildNotificationPatchFromDraft(draft, false, {
      chatId: validation.parsedChatId,
      priority: validation.parsedPriority,
    });
    savingNotifications = { ...savingNotifications, [channelId]: true };
    clearNotificationErrors(channelId);
    try {
      const updated = await updateNotification(channelId, payload);
      config = updated;
      syncNotificationsFromConfig(updated, true);
      const resultKey: IntegrationTestTarget = `notification:${channelId}`;
      if (integrationResults[resultKey]) {
        const nextResults = { ...integrationResults };
        delete nextResults[resultKey];
        integrationResults = nextResults;
      }
      toasts.success(`已保存「${label}」配置，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      notificationErrors = { ...notificationErrors, [channelId]: parsed.summary };
      notificationFieldErrors = { ...notificationFieldErrors, [channelId]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      const nextSaving = { ...savingNotifications };
      delete nextSaving[channelId];
      savingNotifications = nextSaving;
    }
  }

  function openCreateNotification() {
    if (loading || refreshing || creatingNotification) return;
    const existing = config?.sections.notifications ?? [];
    createNotificationDraft = createEmptyNotificationDraft('telegram', existing);
    createNotificationError = '';
    createNotificationFieldErrors = {};
  }

  function clearCreateNotificationErrors() {
    createNotificationError = '';
    createNotificationFieldErrors = {};
  }

  function cancelCreateNotification() {
    if (creatingNotification) return;
    createNotificationDraft = null;
    clearCreateNotificationErrors();
  }

  async function submitCreateNotification(event: SubmitEvent) {
    event.preventDefault();
    if (!createNotificationDraft || loading || creatingNotification) return;
    const draft = createNotificationDraft;
    const existingIds = config?.sections.notifications.map((c) => c.id) ?? [];
    const idError = validateNewNotificationId(draft.channel_id, existingIds);
    const validation = validateNotificationDraftClient(draft);
    const nextFields: Record<string, string> = { ...validation.fieldErrors };
    if (idError) nextFields.id = idError;
    const errorMessages = Object.values(nextFields);
    if (errorMessages.length > 0) {
      createNotificationFieldErrors = nextFields;
      createNotificationError = errorMessages.join('；');
      return;
    }

    const label = draft.name.trim() || draft.channel_id.trim();
    const payload = buildNotificationPatchFromDraft(draft, true, {
      chatId: validation.parsedChatId,
      priority: validation.parsedPriority,
    });
    creatingNotification = true;
    createNotificationError = '';
    createNotificationFieldErrors = {};
    try {
      const updated = await createNotification(payload);
      config = updated;
      createNotificationDraft = null;
      syncNotificationsFromConfig(updated, true);
      toasts.success(`已添加通知渠道「${label}」，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      createNotificationError = parsed.summary;
      createNotificationFieldErrors = parsed.fieldErrors;
      toasts.error(`添加通知渠道失败: ${parsed.summary}`);
    } finally {
      creatingNotification = false;
    }
  }

  async function handleDeleteNotification(channelId: string) {
    if (loading || deletingNotificationId || savingNotifications[channelId]) return;
    const label = notificationDisplayName(channelId);
    deletingNotificationId = channelId;
    clearNotificationErrors(channelId);
    try {
      const updated = await deleteNotification(channelId);
      config = updated;
      syncNotificationsFromConfig(updated, true);
      const resultKey: IntegrationTestTarget = `notification:${channelId}`;
      if (integrationResults[resultKey]) {
        const nextResults = { ...integrationResults };
        delete nextResults[resultKey];
        integrationResults = nextResults;
      }
      toasts.success(`已删除通知渠道「${label}」`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      notificationErrors = { ...notificationErrors, [channelId]: parsed.summary };
      toasts.error(`删除「${label}」失败: ${parsed.summary}`);
    } finally {
      deletingNotificationId = null;
    }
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
    });
  }

  function syncGroupFromUrl() {
    const params = new URLSearchParams(window.location.search);
    activeGroup = parseSettingsGroupParam(params.get('section'));
    const driveParam = params.get('drive')?.trim() || null;
    if (config) {
      const target = resolveDriveModalFromConfig(config, driveParam);
      if (target === 'new' && !createDriveDraft) {
        createDriveDraft = createEmptyDriveDraft('pan123', config.sections.drives);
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
      return createDriveDirty;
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
      return driveAuthMap;
    },
    get savingDrives() {
      return savingDrives;
    },
    get driveErrors() {
      return driveErrors;
    },
    get driveFieldErrors() {
      return driveFieldErrors;
    },
    get deletingDriveId() {
      return deletingDriveId;
    },
    get reorderingDrives() {
      return reorderingDrives;
    },
    get createDriveDraft() {
      return createDriveDraft;
    },
    set createDriveDraft(value: DriveDraft | null) {
      createDriveDraft = value;
    },
    get creatingDrive() {
      return creatingDrive;
    },
    get createDriveError() {
      return createDriveError;
    },
    get createDriveFieldErrors() {
      return createDriveFieldErrors;
    },
    get dirtySites() {
      return dirtySites;
    },
    get savingSites() {
      return savingSites;
    },
    get siteErrors() {
      return siteErrors;
    },
    get siteFieldErrors() {
      return siteFieldErrors;
    },
    get deletingSiteId() {
      return deletingSiteId;
    },
    get createSiteDraft() {
      return createSiteDraft;
    },
    set createSiteDraft(value: SourceSiteDraft | null) {
      createSiteDraft = value;
    },
    get createSiteDirty() {
      return createSiteDirty;
    },
    get creatingSite() {
      return creatingSite;
    },
    get createSiteError() {
      return createSiteError;
    },
    get createSiteFieldErrors() {
      return createSiteFieldErrors;
    },
    get dirtyNotifications() {
      return dirtyNotifications;
    },
    get savingNotifications() {
      return savingNotifications;
    },
    get notificationErrors() {
      return notificationErrors;
    },
    get notificationFieldErrors() {
      return notificationFieldErrors;
    },
    get deletingNotificationId() {
      return deletingNotificationId;
    },
    get createNotificationDraft() {
      return createNotificationDraft;
    },
    set createNotificationDraft(value: NotificationDraft | null) {
      createNotificationDraft = value;
    },
    get createNotificationDirty() {
      return createNotificationDirty;
    },
    get creatingNotification() {
      return creatingNotification;
    },
    get createNotificationError() {
      return createNotificationError;
    },
    get createNotificationFieldErrors() {
      return createNotificationFieldErrors;
    },
    get testingIntegration() {
      return testingIntegration;
    },
    get integrationResults() {
      return integrationResults;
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
      return dirtyDrives;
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
    handleDriveQrStatus,
    runDriveAuthAction,
    runIntegrationTest,
    runSiteTest,
    runNotificationTest,
    resetSection,
    resetDrive,
    submitDrive,
    openCreateDrive,
    cancelCreateDrive,
    submitCreateDrive,
    handleDeleteDrive,
    handleMoveDrive,
    resetSite,
    submitSite,
    openCreateSite,
    cancelCreateSite,
    submitCreateSite,
    handleDeleteSite,
    resetNotification,
    submitNotification,
    openCreateNotification,
    clearCreateNotificationErrors,
    cancelCreateNotification,
    submitCreateNotification,
    handleDeleteNotification,
    submitSourcesTelegram,
    submitSourcesParsers,
    submitMetadata,
    submitMediaLocal,
    submitMediaServer,
    submitMediaEmby,
    syncGroupFromUrl,
  };
}
