import {
  clearDriveAuthCache,
  createDrive,
  deleteDrive,
  getDriveAuthStatus,
  reauthorizeDriveAuth,
  reorderDrives,
  testDriveAuth,
  updateDrive,
  type ConfigResponse,
  type DriveAuthStatus,
  type DriveConfigView,
} from '../api';
import {
  buildDrivePatchFromDraft,
  computeDirtyDrives,
  createEmptyDriveDraft,
  driveDraftFromView,
  isCreateDriveDraftDirty,
  moveDriveOrder,
  parseConfigApiError,
  parseDriveAuthApiError,
  saveSectionToast,
  sortDrivesForDisplay,
  validateNewDriveId,
  type DriveAuthMap,
  type DriveAuthSlot,
  type DriveDraft,
  type DriveModalTarget,
  type SettingsGroupId,
} from '../settingsState';
import { toasts } from '../toast.svelte';
import { writeUrlState } from './settingsUrl';
import { parseIntegerValue } from './validation';

export interface DrivesControllerDeps {
  getConfig: () => ConfigResponse | null;
  setConfig: (data: ConfigResponse) => void;
  getDrivesDraft: () => DriveDraft[];
  setDrivesDraft: (drives: DriveDraft[]) => void;
  isLoading: () => boolean;
  isRefreshing: () => boolean;
  isDrivesDirty: () => boolean;
  getActiveDriveModal: () => DriveModalTarget | null;
  setActiveDriveModal: (target: DriveModalTarget | null) => void;
  setActiveGroup: (group: SettingsGroupId) => void;
  onCloseDriveModal: (discardDirty: boolean) => void;
}

export function createDrivesController(deps: DrivesControllerDeps) {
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

  const dirtyDrives = $derived(computeDirtyDrives(deps.getConfig(), deps.getDrivesDraft()));
  const createDriveDirty = $derived(
    createDriveDraft !== null && isCreateDriveDraftDirty(createDriveDraft),
  );
  const isBusy = $derived(
    Object.values(savingDrives).some(Boolean) ||
      creatingDrive ||
      reorderingDrives ||
      deletingDriveId !== null,
  );

  function driveDisplayName(driveId: string): string {
    const found = deps.getConfig()?.sections.drives.find((d) => d.id === driveId);
    return found?.name || driveId;
  }

  function clearDriveErrors(driveId: string) {
    const nextErr = { ...driveErrors };
    delete nextErr[driveId];
    driveErrors = nextErr;
    const nextField = { ...driveFieldErrors };
    delete nextField[driveId];
    driveFieldErrors = nextField;
  }

  function clearCreateDriveErrors() {
    createDriveError = '';
    createDriveFieldErrors = {};
  }

  function resetTransientState() {
    driveErrors = {};
    driveFieldErrors = {};
    createDriveDraft = null;
    clearCreateDriveErrors();
  }

  function ensureCreateDraft(drives: readonly DriveConfigView[], clearErrors = false) {
    if (!createDriveDraft) {
      createDriveDraft = createEmptyDriveDraft('pan123', drives);
      if (clearErrors) {
        clearCreateDriveErrors();
      }
    }
  }

  function discardCreateDraft() {
    createDriveDraft = null;
    clearCreateDriveErrors();
  }

  function syncDrivesFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentDrives = deps.getDrivesDraft();
    const currentDirty = preserveOtherDirty
      ? computeDirtyDrives(deps.getConfig(), currentDrives)
      : {};
    const existingDraftById = new Map(currentDrives.map((d) => [d.drive_id, d]));
    const serverDrives = sortDrivesForDisplay(data.sections.drives);
    const merged = serverDrives.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return driveDraftFromView(view);
    });
    deps.setDrivesDraft(merged);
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
    if (deps.isLoading() || slot?.busyAction || slot?.loading || slot?.unsupported) return;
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

  function resetDrive(driveId: string) {
    const config = deps.getConfig();
    if (deps.isLoading() || !config) return;
    const serverDrive = config.sections.drives.find((d) => d.id === driveId);
    if (!serverDrive) return;
    deps.setDrivesDraft(
      deps.getDrivesDraft().map((d) => (d.drive_id === driveId ? driveDraftFromView(serverDrive) : d)),
    );
    clearDriveErrors(driveId);
  }

  async function submitDrive(driveId: string, event: SubmitEvent) {
    event.preventDefault();
    if (deps.isLoading() || savingDrives[driveId] || reorderingDrives || deletingDriveId) return;
    const draft = deps.getDrivesDraft().find((d) => d.drive_id === driveId);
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
      deps.setConfig(updated);
      syncDrivesFromConfig(updated, true);
      if (deps.getActiveDriveModal() === driveId) {
        deps.setActiveDriveModal(null);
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
    if (deps.isLoading() || deps.isRefreshing() || reorderingDrives) return;
    const existing = deps.getConfig()?.sections.drives ?? [];
    createDriveDraft = createEmptyDriveDraft('pan123', existing);
    clearCreateDriveErrors();
    deps.setActiveGroup('drives');
    deps.setActiveDriveModal('new');
    writeUrlState('drives', 'new');
  }

  function cancelCreateDrive() {
    if (creatingDrive) return;
    deps.onCloseDriveModal(true);
  }

  async function submitCreateDrive(event: SubmitEvent) {
    event.preventDefault();
    if (!createDriveDraft || deps.isLoading() || creatingDrive) return;
    const draft = createDriveDraft;
    const existingIds = deps.getConfig()?.sections.drives.map((d) => d.id) ?? [];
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
    clearCreateDriveErrors();
    let created = false;
    try {
      const updated = await createDrive(payload);
      deps.setConfig(updated);
      createDriveDraft = null;
      syncDrivesFromConfig(updated, true);
      deps.setActiveGroup('drives');
      deps.setActiveDriveModal(null);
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
    if (deps.isLoading() || deletingDriveId || reorderingDrives || savingDrives[driveId]) return;
    const label = driveDisplayName(driveId);
    deletingDriveId = driveId;
    clearDriveErrors(driveId);
    try {
      const updated = await deleteDrive(driveId);
      deps.setConfig(updated);
      const nextAuth = { ...driveAuthMap };
      delete nextAuth[driveId];
      driveAuthMap = nextAuth;
      syncDrivesFromConfig(updated, true);
      if (deps.getActiveDriveModal() === driveId) {
        deps.setActiveDriveModal(null);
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
    if (deps.isLoading() || reorderingDrives || deps.isDrivesDirty() || !deps.getConfig()) return;
    const orderedIds = deps.getDrivesDraft().map((d) => d.drive_id);
    const nextIds = moveDriveOrder(orderedIds, index, direction);
    if (!nextIds) return;
    reorderingDrives = true;
    try {
      const updated = await reorderDrives(nextIds);
      deps.setConfig(updated);
      syncDrivesFromConfig(updated, false);
      toasts.success('已更新网盘优先级顺序');
    } catch (err) {
      const parsed = parseConfigApiError(err);
      toasts.error(`调整排序失败: ${parsed.summary}`);
    } finally {
      reorderingDrives = false;
    }
  }

  return {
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
    get dirtyDrives() {
      return dirtyDrives;
    },
    get createDriveDirty() {
      return createDriveDirty;
    },
    get isBusy() {
      return isBusy;
    },
    resetTransientState,
    ensureCreateDraft,
    discardCreateDraft,
    loadAllDriveAuthStatuses,
    handleDriveQrStatus,
    runDriveAuthAction,
    resetDrive,
    submitDrive,
    openCreateDrive,
    cancelCreateDrive,
    submitCreateDrive,
    handleDeleteDrive,
    handleMoveDrive,
  };
}
