import { tick } from 'svelte';
import { copyToClipboard } from '../clipboard';
import {
  clearDriveAuthCache,
  createDrive,
  deleteDrive,
  getConfig,
  getDriveAuthStatus,
  reauthorizeDriveAuth,
  reorderDrives,
  testDriveAuth,
  testIntegrationConnection,
  updateConfigSection,
  updateDrive,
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
  buildSectionDraft,
  computeDirtyDrives,
  computeDirtySections,
  computeGroupIndicator,
  computeReadinessItems,
  createEmptyDriveDraft,
  createInitialDrafts,
  driveAuthSummaryBanner,
  driveDraftFromView,
  hasAnyDirtySection,
  integrationDisplayName,
  isCreateDriveDraftDirty,
  isIntegrationTestableSection,
  moveDriveOrder,
  parseConfigApiError,
  parseDriveAuthApiError,
  parseIntegrationCheckError,
  parseSettingsGroupParam,
  pendingRestartLabel,
  saveSectionToast,
  sortDrivesForDisplay,
  toSecretUpdate,
  validateNewDriveId,
  type DriveAuthMap,
  type DriveAuthSlot,
  type DriveDraft,
  type DriveModalTarget,
  type GroupIndicator,
  type SettingsDrafts,
  type SettingsGroupId,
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
  const dirtyMap = $derived(computeDirtySections(config, drafts, createDriveDirty));
  const hasUnsavedChanges = $derived(hasAnyDirtySection(dirtyMap));
  const anySaving = $derived(
    Object.values(saving).some(Boolean) ||
      Object.values(savingDrives).some(Boolean) ||
      creatingDrive ||
      reorderingDrives ||
      deletingDriveId !== null,
  );
  const refreshing = $derived(loading && config !== null);

  const readinessItems = $derived(config ? computeReadinessItems(config, driveAuthMap) : []);
  const groupIndicators = $derived<Record<SettingsGroupId, GroupIndicator | null>>({
    drives: computeGroupIndicator('drives', config, driveAuthMap, dirtyMap),
    sources: computeGroupIndicator('sources', config, driveAuthMap, dirtyMap),
    library: computeGroupIndicator('library', config, driveAuthMap, dirtyMap),
    messaging: computeGroupIndicator('messaging', config, driveAuthMap, dirtyMap),
    playback: computeGroupIndicator('playback', config, driveAuthMap, dirtyMap),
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

  function syncSectionDraft<K extends EditableConfigSection>(section: K, data: ConfigResponse) {
    drafts = {
      ...drafts,
      [section]: buildSectionDraft(section, data),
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
      if (isIntegrationTestableSection(section)) {
        const nextResults = { ...integrationResults };
        delete nextResults[section];
        integrationResults = nextResults;
      }
    } catch (err) {
      const parsed = parseConfigApiError(err);
      sectionError = { ...sectionError, [section]: parsed.summary };
      fieldErrors = { ...fieldErrors, [section]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      saving = { ...saving, [section]: false };
    }
  }

  async function runIntegrationTest(target: IntegrationTestTarget) {
    if (loading || testingIntegration[target] || saving[target] || dirtyMap[target]) return;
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

  function submitPan1(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('pan1', '123 分享社区', {
      base_url: drafts.pan1.base_url,
      cookie: toSecretUpdate(drafts.pan1.cookie, true),
      reply_message: drafts.pan1.reply_message,
    });
  }

  function submitPan115(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const interval = parseIntegerField(
      'pan115',
      'request_interval_ms',
      drafts.pan115.request_interval_ms,
      '请求间隔',
    );
    if (interval === null) return;
    void saveSection('pan115', '115 分享解析', {
      request_interval_ms: interval,
    });
  }

  function submitLibrary(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('library', '媒体库路径', {
      local_path: drafts.library.local_path,
    });
  }

  function submitMediaServer(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const port = parseIntegerField('media_server', 'port', drafts.media_server.port, '端口');
    if (port === null) return;
    void saveSection('media_server', 'Media Server', {
      host: drafts.media_server.host,
      port,
      advertise_base_url: drafts.media_server.advertise_base_url.trim() || null,
      strm_path_prefix: drafts.media_server.strm_path_prefix,
    });
  }

  function submitTmdb(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('tmdb', 'TMDB 元数据', {
      api_key: toSecretUpdate(drafts.tmdb.api_key, true),
    });
  }

  function submitOpenai(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('openai', 'OpenAI 标题解析', {
      api_key: toSecretUpdate(drafts.openai.api_key, true),
      base_url: drafts.openai.base_url,
      model: drafts.openai.model,
    });
  }

  function submitTelegram(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const userId = parseIntegerField('telegram', 'user_id', drafts.telegram.user_id, 'User ID');
    if (userId === null) return;
    void saveSection('telegram', 'Telegram 机器人', {
      bot_token: toSecretUpdate(drafts.telegram.bot_token, true),
      user_id: userId,
      api_url: drafts.telegram.api_url.trim() || null,
    });
  }

  function submitEmby(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    void saveSection('emby', 'Emby 增量通知', {
      enable: drafts.emby.enable,
      server_url: drafts.emby.server_url.trim() || null,
      api_key: toSecretUpdate(drafts.emby.api_key, true),
      path_mapping: {
        local_prefix: drafts.emby.local_prefix,
        emby_prefix: drafts.emby.emby_prefix,
      },
    });
  }

  function submitEmbyProxy(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    const port = parseIntegerField('emby_proxy', 'port', drafts.emby_proxy.port, '端口');
    if (port === null) return;
    void saveSection('emby_proxy', 'Emby 播放代理', {
      enable: drafts.emby_proxy.enable,
      host: drafts.emby_proxy.host,
      port,
      upstream_base_url: drafts.emby_proxy.upstream_base_url.trim() || null,
      api_key: toSecretUpdate(drafts.emby_proxy.api_key, true),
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
    resetSection,
    resetDrive,
    submitDrive,
    openCreateDrive,
    cancelCreateDrive,
    submitCreateDrive,
    handleDeleteDrive,
    handleMoveDrive,
    submitPan1,
    submitPan115,
    submitLibrary,
    submitMediaServer,
    submitTmdb,
    submitOpenai,
    submitTelegram,
    submitEmby,
    submitEmbyProxy,
    syncGroupFromUrl,
  };
}
