<script lang="ts">
  import { onMount, tick } from 'svelte';
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Skeleton from '../lib/Skeleton.svelte';
  import DrivesGroup from '../lib/settings/DrivesGroup.svelte';
  import LibraryGroup from '../lib/settings/LibraryGroup.svelte';
  import MessagingGroup from '../lib/settings/MessagingGroup.svelte';
  import PlaybackGroup from '../lib/settings/PlaybackGroup.svelte';
  import SettingsReadinessBar from '../lib/settings/SettingsReadinessBar.svelte';
  import SettingsSidebar from '../lib/settings/SettingsSidebar.svelte';
  import '../lib/settings/settings.css';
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
  } from '../lib/api';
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
    type GroupIndicator,
    type SettingsDrafts,
    type SettingsGroupId,
  } from '../lib/settingsState';
  import { toasts } from '../lib/toast.svelte';

  let loading = $state(true);
  let loadInFlight = false;
  let loadError = $state('');
  let config = $state<ConfigResponse | null>(null);
  let activeGroup = $state<SettingsGroupId>(
    parseSettingsGroupParam(
      typeof window !== 'undefined'
        ? new URLSearchParams(window.location.search).get('section')
        : null,
    ),
  );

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

  function syncAllDrafts(data: ConfigResponse) {
    drafts = buildAllDrafts(data);
    sectionError = {};
    fieldErrors = {};
    driveErrors = {};
    driveFieldErrors = {};
    createDriveDraft = null;
    createDriveError = '';
    createDriveFieldErrors = {};
  }

  async function selectGroup(group: SettingsGroupId, anchorId?: string) {
    activeGroup = group;
    if (typeof window !== 'undefined') {
      const url = new URL(window.location.href);
      if (group === 'drives') {
        url.searchParams.delete('section');
      } else {
        url.searchParams.set('section', group);
      }
      window.history.replaceState(
        window.history.state,
        '',
        `${url.pathname}${url.search}${url.hash}`,
      );
    }
    if (anchorId) {
      await tick();
      document.getElementById(anchorId)?.scrollIntoView?.({
        behavior: 'smooth',
        block: 'start',
      });
    }
  }

  async function fetchDriveAuthSlot(driveId: string, existing?: DriveAuthSlot): Promise<DriveAuthSlot> {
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
      await loadAllDriveAuthStatuses(loadedConfig.sections.drives);
      config = loadedConfig;
      syncAllDrafts(loadedConfig);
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
      await navigator.clipboard.writeText(config.config_path);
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

  function parseIntegerValue(raw: string | number, label: string): { value: number } | { error: string } {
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
    try {
      const updated = await updateDrive(driveId, payload);
      config = updated;
      syncDrivesFromConfig(updated, true);
      const toast = saveSectionToast('drives', label, updated.pending_restart_sections);
      if (toast.kind === 'warning') {
        toasts.warning(toast.message);
      } else {
        toasts.success(toast.message);
      }
      await loadSingleDriveAuthStatus(driveId);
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
  }

  function openCreateDrive() {
    if (loading || refreshing || reorderingDrives) return;
    const existing = config?.sections.drives ?? [];
    createDriveDraft = createEmptyDriveDraft('pan123', existing);
    createDriveError = '';
    createDriveFieldErrors = {};
  }

  function cancelCreateDrive() {
    if (creatingDrive) return;
    createDriveDraft = null;
    createDriveError = '';
    createDriveFieldErrors = {};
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
    try {
      const updated = await createDrive(payload);
      config = updated;
      createDriveDraft = null;
      syncDrivesFromConfig(updated, true);
      toasts.success(`已添加网盘「${label}」，已立即生效`);
      await loadSingleDriveAuthStatus(createdId);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      createDriveError = parsed.summary;
      createDriveFieldErrors = parsed.fieldErrors;
      toasts.error(`添加网盘失败: ${parsed.summary}`);
    } finally {
      creatingDrive = false;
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

  onMount(() => {
    void loadConfig();
  });

  $effect(() => {
    if (!hasUnsavedChanges) {
      confirmingRefresh = false;
    }
  });

  $effect(() => {
    if (typeof window === 'undefined') return;
    const onPopState = () => {
      activeGroup = parseSettingsGroupParam(
        new URLSearchParams(window.location.search).get('section'),
      );
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  });

  $effect(() => {
    if (typeof window === 'undefined' || !hasUnsavedChanges) return;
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
      {#if confirmingRefresh}
        <div class="refresh-confirm" role="alert">
          <span class="refresh-confirm-text">有未保存更改，刷新将覆盖当前草稿</span>
          <button
            type="button"
            class="btn btn-danger-ghost btn-sm"
            disabled={loading || anySaving}
            onclick={() => void loadConfig()}
          >
            确认刷新
          </button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={loading}
            onclick={() => (confirmingRefresh = false)}
          >
            取消
          </button>
        </div>
      {:else}
        <button
          type="button"
          class="btn btn-ghost"
          disabled={loading || anySaving}
          aria-busy={refreshing || undefined}
          onclick={handleRefreshClick}
        >
          <RefreshCw size={15} class={refreshing ? 'refresh-spin' : ''} />
          <span>{refreshing ? '刷新中...' : '刷新配置'}</span>
        </button>
      {/if}
    </div>
  </header>

  {#if loadError}
    <div class="banner banner-error" role="alert">
      <AlertTriangle size={18} />
      <div class="banner-content">
        <strong>无法读取配置：{loadError}</strong>
      </div>
    </div>
  {/if}

  {#if loading && !config}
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
  {:else if config}
    <SettingsReadinessBar
      items={readinessItems}
      authAlert={authAttentionBanner}
      {pendingRestartLabels}
      {activeGroup}
      onNavigate={(group, anchorId) => void selectGroup(group, anchorId)}
    />

    <div class="settings-shell">
      <SettingsSidebar
        {activeGroup}
        configPath={config.config_path}
        indicators={groupIndicators}
        onSelect={(group) => void selectGroup(group)}
      />

      <div class="settings-workspace" role="tabpanel" aria-label={currentGroup.label}>
        <div class="workspace-head">
          <h2 class="workspace-title">{currentGroup.label}</h2>
          <p class="workspace-desc">{currentGroup.description}</p>
        </div>

        <div class="workspace-bands">
          {#if activeGroup === 'drives'}
            <DrivesGroup
              bind:drafts
              {pendingRestartSections}
              {dirtyMap}
              {dirtyDrives}
              {saving}
              {savingDrives}
              {deletingDriveId}
              {reorderingDrives}
              {refreshing}
              {sectionError}
              {fieldErrors}
              {driveErrors}
              {driveFieldErrors}
              {driveAuthMap}
              bind:createDriveDraft
              {creatingDrive}
              {createDriveError}
              {createDriveFieldErrors}
              {testingIntegration}
              {integrationResults}
              onOpenCreateDrive={openCreateDrive}
              onCancelCreateDrive={cancelCreateDrive}
              onSubmitCreateDrive={submitCreateDrive}
              onDriveAuthAction={(driveId, action) => void runDriveAuthAction(driveId, action)}
              onDriveQrStatus={(driveId, status, confirmed) =>
                void handleDriveQrStatus(driveId, status, confirmed)}
              onMoveDrive={(idx, dir) => void handleMoveDrive(idx, dir)}
              onDeleteDrive={(driveId) => void handleDeleteDrive(driveId)}
              onSubmitDrive={(driveId, e) => void submitDrive(driveId, e)}
              onResetDrive={resetDrive}
              onRunTest={(target) => void runIntegrationTest(target)}
              onResetSection={resetSection}
              onSubmitPan1={submitPan1}
              onSubmitPan115={submitPan115}
            />
          {:else if activeGroup === 'library'}
            <LibraryGroup
              bind:drafts
              {pendingRestartSections}
              {dirtyMap}
              {saving}
              {refreshing}
              {sectionError}
              {fieldErrors}
              {testingIntegration}
              {integrationResults}
              onRunTest={(target) => void runIntegrationTest(target)}
              onResetSection={resetSection}
              onSubmitLibrary={submitLibrary}
              onSubmitTmdb={submitTmdb}
              onSubmitOpenai={submitOpenai}
            />
          {:else if activeGroup === 'messaging'}
            <MessagingGroup
              bind:drafts
              {pendingRestartSections}
              {dirtyMap}
              {saving}
              {refreshing}
              {sectionError}
              {fieldErrors}
              {testingIntegration}
              {integrationResults}
              onRunTest={(target) => void runIntegrationTest(target)}
              onResetSection={resetSection}
              onSubmitTelegram={submitTelegram}
            />
          {:else}
            <PlaybackGroup
              {config}
              bind:drafts
              {pendingRestartSections}
              {dirtyMap}
              {saving}
              {refreshing}
              {sectionError}
              {fieldErrors}
              {testingIntegration}
              {integrationResults}
              onRunTest={(target) => void runIntegrationTest(target)}
              onResetSection={resetSection}
              onSubmitMediaServer={submitMediaServer}
              onSubmitEmby={submitEmby}
              onSubmitEmbyProxy={submitEmbyProxy}
            />
          {/if}
        </div>
      </div>
    </div>

    <footer class="mobile-config-bar" aria-label="配置文件位置">
      <div class="mobile-config-meta">
        <span class="mobile-config-label">配置文件</span>
        <span class="mobile-config-path mono" title={config.config_path}>{config.config_path}</span>
      </div>
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        onclick={() => void copyMobileConfigPath()}
      >
        {#if mobilePathCopied}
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
    max-width: 1160px;
    margin: 0 auto;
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
    color: #ffffff;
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
    border: 1px solid rgba(245, 158, 11, 0.32);
    background: rgba(245, 158, 11, 0.08);
  }

  .refresh-confirm-text {
    font-size: 12.5px;
    color: #fde68a;
  }

  .banner-content {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .settings-shell {
    display: flex;
    align-items: flex-start;
    gap: 36px;
  }

  .settings-workspace {
    flex: 1;
    min-width: 0;
  }

  .workspace-head {
    padding-bottom: 16px;
  }

  .workspace-title {
    margin: 0;
    font-size: 17px;
    font-weight: 650;
    line-height: 1.35;
    color: #ffffff;
  }

  .workspace-desc {
    margin: 4px 0 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--color-bb-muted);
    max-width: 65ch;
  }

  .workspace-bands {
    display: flex;
    flex-direction: column;
  }

  .loading-shell {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .loading-sidebar {
    width: 236px;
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
      gap: 18px;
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
      gap: 2px;
      min-width: 0;
      flex: 1;
    }

    .mobile-config-label {
      font-size: 11.5px;
      font-weight: 600;
      color: var(--color-bb-muted);
    }

    .mobile-config-path {
      font-size: 12px;
      color: #cbd5e1;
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
