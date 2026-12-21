import type {
  NotificationChannelPatch,
  NotificationChannelView,
  NotificationProviderKind,
} from '../api';
import {
  UNCONFIGURED_SECRET,
  createSecretFieldState,
  isSecretFieldDirty,
  toSecretUpdate,
  type SecretFieldState,
} from './secrets';

export function notificationProviderLabel(provider: NotificationProviderKind): string {
  switch (provider) {
    case 'telegram':
      return 'Telegram 通知';
  }
}

export function suggestNotificationId(
  provider: NotificationProviderKind,
  existingIds: readonly string[],
): string {
  const taken = new Set(existingIds.map((id) => id.trim()));
  const prefix = provider === 'telegram' ? 'tg' : provider;
  const base = `${prefix}-main`;
  if (!taken.has(base)) {
    return base;
  }
  let suffix = 2;
  while (taken.has(`${prefix}-${suffix}`)) {
    suffix += 1;
  }
  return `${prefix}-${suffix}`;
}

export function suggestNotificationName(
  provider: NotificationProviderKind,
  existingChannels: readonly { provider: NotificationProviderKind }[],
): string {
  const base = notificationProviderLabel(provider);
  const count = existingChannels.filter((c) => c.provider === provider).length;
  return count === 0 ? base : `${base} ${count + 1}`;
}

export function validateNewNotificationId(
  rawId: string,
  existingIds: readonly string[],
): string | null {
  const id = rawId.trim();
  if (!id) {
    return '渠道 ID 不能为空';
  }
  if (id.length > 64 || !/^[A-Za-z0-9_-]+$/.test(id)) {
    return '渠道 ID 须为 1 至 64 位字母、数字、下划线或连字符';
  }
  if (id === 'reorder') {
    return '渠道 ID 不能为保留字 reorder';
  }
  if (existingIds.includes(id)) {
    return `渠道 ID "${id}" 已存在`;
  }
  return null;
}

export interface NotificationDraft {
  channel_id: string;
  exists: boolean;
  provider: NotificationProviderKind;
  name: string;
  enabled: boolean;
  use_source_bot: boolean;
  bot_token: SecretFieldState;
  chat_id: string;
  api_url: string;
}

export function notificationDraftFromView(channel: NotificationChannelView): NotificationDraft {
  return {
    channel_id: channel.id,
    exists: true,
    provider: channel.provider,
    name: channel.name,
    enabled: channel.enabled,
    use_source_bot: channel.use_source_bot,
    bot_token: createSecretFieldState(channel.bot_token),
    chat_id: String(channel.chat_id),
    api_url: channel.api_url ?? '',
  };
}

export function createEmptyNotificationDraft(
  provider: NotificationProviderKind,
  existingChannels: readonly { id: string; provider: NotificationProviderKind }[],
): NotificationDraft {
  return {
    channel_id: suggestNotificationId(
      provider,
      existingChannels.map((c) => c.id),
    ),
    exists: false,
    provider,
    name: suggestNotificationName(provider, existingChannels),
    enabled: true,
    use_source_bot: true,
    bot_token: createSecretFieldState(UNCONFIGURED_SECRET),
    chat_id: '0',
    api_url: '',
  };
}

export function isCreateNotificationDraftDirty(draft: NotificationDraft): boolean {
  const chatTrimmed = String(draft.chat_id ?? '').trim();
  return (
    !draft.use_source_bot ||
    (chatTrimmed !== '' && chatTrimmed !== '0') ||
    draft.api_url.trim().length > 0 ||
    isSecretFieldDirty(draft.bot_token, true)
  );
}

export function buildNotificationPatchFromDraft(
  draft: NotificationDraft,
  includeId: boolean,
  parsedChatId?: number,
): NotificationChannelPatch {
  const chatTrimmed = String(draft.chat_id).trim();
  const chatId =
    parsedChatId ?? (/^-?\d+$/.test(chatTrimmed) ? Number(chatTrimmed) : 0);
  return {
    ...(includeId ? { id: draft.channel_id.trim() } : {}),
    name: draft.name,
    provider: draft.provider,
    enabled: draft.enabled,
    use_source_bot: draft.use_source_bot,
    bot_token: toSecretUpdate(draft.bot_token, true),
    chat_id: chatId,
    api_url: draft.api_url.trim() || null,
  };
}

export function isNotificationDraftDirty(
  channel: NotificationChannelView,
  draft: NotificationDraft,
): boolean {
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  return (
    draft.name !== channel.name ||
    draft.enabled !== channel.enabled ||
    draft.use_source_bot !== channel.use_source_bot ||
    trimStr(draft.chat_id) !== String(channel.chat_id) ||
    draft.api_url.trim() !== (channel.api_url ?? '') ||
    isSecretFieldDirty(draft.bot_token, true)
  );
}

export function computeDirtyNotifications(
  config: { sections: { notifications: NotificationChannelView[] } } | null,
  channelDrafts: readonly NotificationDraft[],
): Record<string, boolean> {
  if (!config) return {};
  const byId = new Map(config.sections.notifications.map((c) => [c.id, c]));
  const result: Record<string, boolean> = {};
  for (const draft of channelDrafts) {
    const serverChannel = byId.get(draft.channel_id);
    result[draft.channel_id] = serverChannel ? isNotificationDraftDirty(serverChannel, draft) : true;
  }
  return result;
}
