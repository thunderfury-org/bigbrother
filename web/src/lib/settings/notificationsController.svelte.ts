import {
  createNotification,
  deleteNotification,
  updateNotification,
  type ConfigResponse,
  type IntegrationTestTarget,
} from '../api';
import {
  buildNotificationPatchFromDraft,
  computeDirtyNotifications,
  createEmptyNotificationDraft,
  isCreateNotificationDraftDirty,
  notificationDraftFromView,
  parseConfigApiError,
  validateNewNotificationId,
  validateNotificationDraftClient,
  type NotificationDraft,
} from '../settingsState';
import { toasts } from '../toast.svelte';

export interface NotificationsControllerDeps {
  getConfig: () => ConfigResponse | null;
  setConfig: (data: ConfigResponse) => void;
  getNotificationsDraft: () => NotificationDraft[];
  setNotificationsDraft: (notifications: NotificationDraft[]) => void;
  isLoading: () => boolean;
  isRefreshing: () => boolean;
  clearIntegrationResult: (key: IntegrationTestTarget) => void;
}

export function createNotificationsController(deps: NotificationsControllerDeps) {
  let savingNotifications = $state<Record<string, boolean>>({});
  let notificationErrors = $state<Record<string, string>>({});
  let notificationFieldErrors = $state<Record<string, Record<string, string>>>({});
  let deletingNotificationId = $state<string | null>(null);
  let createNotificationDraft = $state<NotificationDraft | null>(null);
  let creatingNotification = $state(false);
  let createNotificationError = $state('');
  let createNotificationFieldErrors = $state<Record<string, string>>({});

  const dirtyNotifications = $derived(
    computeDirtyNotifications(deps.getConfig(), deps.getNotificationsDraft()),
  );
  const createNotificationDirty = $derived(
    createNotificationDraft !== null && isCreateNotificationDraftDirty(createNotificationDraft),
  );
  const isBusy = $derived(
    Object.values(savingNotifications).some(Boolean) ||
      creatingNotification ||
      deletingNotificationId !== null,
  );

  function notificationDisplayName(channelId: string): string {
    const found = deps.getConfig()?.sections.notifications.find((c) => c.id === channelId);
    return found?.name || channelId;
  }

  function clearNotificationErrors(channelId: string) {
    const nextErr = { ...notificationErrors };
    delete nextErr[channelId];
    notificationErrors = nextErr;
    const nextField = { ...notificationFieldErrors };
    delete nextField[channelId];
    notificationFieldErrors = nextField;
  }

  function clearCreateNotificationErrors() {
    createNotificationError = '';
    createNotificationFieldErrors = {};
  }

  function resetTransientState() {
    notificationErrors = {};
    notificationFieldErrors = {};
    createNotificationDraft = null;
    clearCreateNotificationErrors();
  }

  function syncNotificationsFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentNotifications = deps.getNotificationsDraft();
    const currentDirty = preserveOtherDirty
      ? computeDirtyNotifications(deps.getConfig(), currentNotifications)
      : {};
    const existingDraftById = new Map(currentNotifications.map((c) => [c.channel_id, c]));
    const merged = data.sections.notifications.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return notificationDraftFromView(view);
    });
    deps.setNotificationsDraft(merged);
  }

  function resetNotification(channelId: string) {
    const config = deps.getConfig();
    if (deps.isLoading() || !config) return;
    const serverChannel = config.sections.notifications.find((c) => c.id === channelId);
    if (!serverChannel) return;
    deps.setNotificationsDraft(
      deps
        .getNotificationsDraft()
        .map((c) => (c.channel_id === channelId ? notificationDraftFromView(serverChannel) : c)),
    );
    clearNotificationErrors(channelId);
  }

  async function submitNotification(channelId: string, event: SubmitEvent) {
    event.preventDefault();
    if (deps.isLoading() || savingNotifications[channelId] || deletingNotificationId) return;
    const draft = deps.getNotificationsDraft().find((c) => c.channel_id === channelId);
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
      deps.setConfig(updated);
      syncNotificationsFromConfig(updated, true);
      deps.clearIntegrationResult(`notification:${channelId}`);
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
    if (deps.isLoading() || deps.isRefreshing() || creatingNotification) return;
    const existing = deps.getConfig()?.sections.notifications ?? [];
    createNotificationDraft = createEmptyNotificationDraft('telegram', existing);
    clearCreateNotificationErrors();
  }

  function cancelCreateNotification() {
    if (creatingNotification) return;
    createNotificationDraft = null;
    clearCreateNotificationErrors();
  }

  async function submitCreateNotification(event: SubmitEvent) {
    event.preventDefault();
    if (!createNotificationDraft || deps.isLoading() || creatingNotification) return;
    const draft = createNotificationDraft;
    const existingIds = deps.getConfig()?.sections.notifications.map((c) => c.id) ?? [];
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
    clearCreateNotificationErrors();
    try {
      const updated = await createNotification(payload);
      deps.setConfig(updated);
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
    if (deps.isLoading() || deletingNotificationId || savingNotifications[channelId]) return;
    const label = notificationDisplayName(channelId);
    deletingNotificationId = channelId;
    clearNotificationErrors(channelId);
    try {
      const updated = await deleteNotification(channelId);
      deps.setConfig(updated);
      syncNotificationsFromConfig(updated, true);
      deps.clearIntegrationResult(`notification:${channelId}`);
      toasts.success(`已删除通知渠道「${label}」`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      notificationErrors = { ...notificationErrors, [channelId]: parsed.summary };
      toasts.error(`删除「${label}」失败: ${parsed.summary}`);
    } finally {
      deletingNotificationId = null;
    }
  }

  return {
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
    get isBusy() {
      return isBusy;
    },
    notificationDisplayName,
    resetTransientState,
    resetNotification,
    submitNotification,
    openCreateNotification,
    clearCreateNotificationErrors,
    cancelCreateNotification,
    submitCreateNotification,
    handleDeleteNotification,
  };
}
