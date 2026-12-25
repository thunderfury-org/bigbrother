import type {
  NotificationChannelPatch,
  NotificationChannelView,
  NotificationProviderKind,
  NtfyNotificationChannelView,
} from '../api';
import {
  UNCONFIGURED_SECRET,
  createSecretFieldState,
  isSecretFieldDirty,
  toSecretUpdate,
  type SecretFieldState,
} from './secrets';

export const DEFAULT_NTFY_SERVER_URL = 'https://ntfy.sh';
export const DEFAULT_NTFY_TITLE = 'BigBrother';
export const DEFAULT_NTFY_PRIORITY = 3;

export type NtfyAuthMode = 'none' | 'token' | 'basic';

export function notificationProviderLabel(provider: NotificationProviderKind): string {
  switch (provider) {
    case 'telegram':
      return 'Telegram 通知';
    case 'ntfy':
      return 'ntfy 通知';
  }
}

export function suggestNotificationId(
  provider: NotificationProviderKind,
  existingIds: readonly string[],
): string {
  const taken = new Set(existingIds.map((id) => id.trim()));
  const prefix = provider === 'telegram' ? 'tg' : 'ntfy';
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

export function inferNtfyAuthMode(
  channel: Pick<NtfyNotificationChannelView, 'token' | 'username' | 'password'>,
): NtfyAuthMode {
  if (channel.token.configured) {
    return 'token';
  }
  if (channel.username.trim().length > 0 || channel.password.configured) {
    return 'basic';
  }
  return 'none';
}

export function parseNtfyTagsInput(raw: string): string[] {
  return raw
    .split(/[,，]/)
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
}

export function formatNtfyTagsInput(tags: readonly string[]): string {
  return tags.join(', ');
}

export interface NotificationDraft {
  channel_id: string;
  exists: boolean;
  readonly initial_provider: NotificationProviderKind;
  provider: NotificationProviderKind;
  name: string;
  enabled: boolean;
  // Telegram
  use_source_bot: boolean;
  bot_token: SecretFieldState;
  chat_id: string;
  api_url: string;
  // ntfy
  server_url: string;
  topic: string;
  auth_mode: NtfyAuthMode;
  token: SecretFieldState;
  username: string;
  password: SecretFieldState;
  title: string;
  priority: string;
  tags_input: string;
}

export function notificationDraftFromView(channel: NotificationChannelView): NotificationDraft {
  const base = {
    channel_id: channel.id,
    exists: true,
    initial_provider: channel.provider,
    provider: channel.provider,
    name: channel.name,
    enabled: channel.enabled,
  };
  switch (channel.provider) {
    case 'telegram':
      return {
        ...base,
        use_source_bot: channel.use_source_bot,
        bot_token: createSecretFieldState(channel.bot_token),
        chat_id: String(channel.chat_id),
        api_url: channel.api_url ?? '',
        server_url: DEFAULT_NTFY_SERVER_URL,
        topic: '',
        auth_mode: 'none',
        token: createSecretFieldState(UNCONFIGURED_SECRET),
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        title: DEFAULT_NTFY_TITLE,
        priority: String(DEFAULT_NTFY_PRIORITY),
        tags_input: '',
      };
    case 'ntfy':
      return {
        ...base,
        use_source_bot: true,
        bot_token: createSecretFieldState(UNCONFIGURED_SECRET),
        chat_id: '0',
        api_url: '',
        server_url: channel.server_url,
        topic: channel.topic,
        auth_mode: inferNtfyAuthMode(channel),
        token: createSecretFieldState(channel.token),
        username: channel.username,
        password: createSecretFieldState(channel.password),
        title: channel.title,
        priority: String(channel.priority),
        tags_input: formatNtfyTagsInput(channel.tags),
      };
  }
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
    initial_provider: provider,
    provider,
    name: suggestNotificationName(provider, existingChannels),
    enabled: true,
    use_source_bot: true,
    bot_token: createSecretFieldState(UNCONFIGURED_SECRET),
    chat_id: '0',
    api_url: '',
    server_url: DEFAULT_NTFY_SERVER_URL,
    topic: '',
    auth_mode: 'none',
    token: createSecretFieldState(UNCONFIGURED_SECRET),
    username: '',
    password: createSecretFieldState(UNCONFIGURED_SECRET),
    title: DEFAULT_NTFY_TITLE,
    priority: String(DEFAULT_NTFY_PRIORITY),
    tags_input: '',
  };
}

export function isCreateNotificationDraftDirty(draft: NotificationDraft): boolean {
  if (draft.provider !== draft.initial_provider) {
    return true;
  }
  if (draft.provider === 'telegram') {
    const chatTrimmed = String(draft.chat_id ?? '').trim();
    return (
      !draft.use_source_bot ||
      (chatTrimmed !== '' && chatTrimmed !== '0') ||
      draft.api_url.trim().length > 0 ||
      isSecretFieldDirty(draft.bot_token, true)
    );
  }
  const serverTrimmed = draft.server_url.trim();
  const titleTrimmed = draft.title.trim();
  const priorityTrimmed = String(draft.priority ?? '').trim();
  return (
    draft.topic.trim().length > 0 ||
    (serverTrimmed.length > 0 && serverTrimmed !== DEFAULT_NTFY_SERVER_URL) ||
    draft.auth_mode !== 'none' ||
    (titleTrimmed.length > 0 && titleTrimmed !== DEFAULT_NTFY_TITLE) ||
    (priorityTrimmed.length > 0 && priorityTrimmed !== String(DEFAULT_NTFY_PRIORITY)) ||
    parseNtfyTagsInput(draft.tags_input).length > 0
  );
}

export interface NotificationDraftValidation {
  fieldErrors: Record<string, string>;
  parsedChatId?: number;
  parsedPriority?: number;
}

export function validateNotificationDraftClient(
  draft: NotificationDraft,
): NotificationDraftValidation {
  const fieldErrors: Record<string, string> = {};
  if (draft.provider === 'telegram') {
    const trimmed = String(draft.chat_id).trim();
    if (!/^-?\d+$/.test(trimmed)) {
      fieldErrors.chat_id = 'Chat ID 必须是整数';
      return { fieldErrors };
    }
    const parsed = Number(trimmed);
    if (!Number.isSafeInteger(parsed)) {
      fieldErrors.chat_id = 'Chat ID 数值超出安全整数范围';
      return { fieldErrors };
    }
    return { fieldErrors, parsedChatId: parsed };
  }

  const topic = draft.topic.trim();
  if (draft.enabled && !topic) {
    fieldErrors.topic = '启用 ntfy 通知渠道时目标主题不能为空';
  } else if (topic && /[\s/?#]/.test(topic)) {
    fieldErrors.topic = '目标主题不能包含空白字符或 /、?、# 分隔符';
  }

  const prioRaw = String(draft.priority).trim();
  let parsedPriority: number | undefined;
  if (!/^\d+$/.test(prioRaw)) {
    fieldErrors.priority = '推送优先级必须是 1 到 5 之间的整数';
  } else {
    const value = Number(prioRaw);
    if (!Number.isSafeInteger(value) || value < 1 || value > 5) {
      fieldErrors.priority = '推送优先级必须在 1 到 5 之间';
    } else {
      parsedPriority = value;
    }
  }

  if (draft.auth_mode === 'token') {
    const hasExistingToken = draft.token.status.configured && !draft.token.pendingClear;
    if (!hasExistingToken && draft.token.input.trim().length === 0) {
      fieldErrors.token = '请输入 Access Token，或切换到无鉴权';
    }
  } else if (draft.auth_mode === 'basic') {
    if (draft.username.trim().length === 0) {
      fieldErrors.username = '使用用户名密码鉴权时用户名不能为空';
    }
    const hasExistingPassword = draft.password.status.configured && !draft.password.pendingClear;
    if (!hasExistingPassword && draft.password.input.length === 0) {
      fieldErrors.password = '使用用户名密码鉴权时密码不能为空';
    }
  }

  return { fieldErrors, parsedPriority };
}

export function buildNotificationPatchFromDraft(
  draft: NotificationDraft,
  includeId: boolean,
  overrides?: { chatId?: number; priority?: number },
): NotificationChannelPatch {
  const base = {
    ...(includeId ? { id: draft.channel_id.trim() } : {}),
    name: draft.name,
    provider: draft.provider,
    enabled: draft.enabled,
  };
  if (draft.provider === 'telegram') {
    const chatTrimmed = String(draft.chat_id).trim();
    const chatId = overrides?.chatId ?? (/^-?\d+$/.test(chatTrimmed) ? Number(chatTrimmed) : 0);
    return {
      ...base,
      use_source_bot: draft.use_source_bot,
      bot_token: toSecretUpdate(draft.bot_token, true),
      chat_id: chatId,
      api_url: draft.api_url.trim() || null,
    };
  }

  const priorityTrimmed = String(draft.priority).trim();
  const priority =
    overrides?.priority ??
    (/^\d+$/.test(priorityTrimmed) ? Number(priorityTrimmed) : DEFAULT_NTFY_PRIORITY);
  const authFields =
    draft.auth_mode === 'none'
      ? {
          token: { action: 'clear' } as const,
          username: '',
          password: { action: 'clear' } as const,
        }
      : draft.auth_mode === 'token'
        ? {
            token: toSecretUpdate(draft.token, true),
            username: '',
            password: { action: 'clear' } as const,
          }
        : {
            token: { action: 'clear' } as const,
            username: draft.username.trim(),
            password: toSecretUpdate(draft.password, false),
          };

  return {
    ...base,
    server_url: draft.server_url.trim(),
    topic: draft.topic.trim(),
    ...authFields,
    title: draft.title.trim(),
    priority,
    tags: parseNtfyTagsInput(draft.tags_input),
  };
}

export function isNotificationDraftDirty(
  channel: NotificationChannelView,
  draft: NotificationDraft,
): boolean {
  if (channel.provider !== draft.provider) {
    return true;
  }
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  if (channel.provider === 'telegram') {
    return (
      draft.name !== channel.name ||
      draft.enabled !== channel.enabled ||
      draft.use_source_bot !== channel.use_source_bot ||
      trimStr(draft.chat_id) !== String(channel.chat_id) ||
      draft.api_url.trim() !== (channel.api_url ?? '') ||
      isSecretFieldDirty(draft.bot_token, true)
    );
  }
  const serverTags = channel.tags.join('\0');
  const draftTags = parseNtfyTagsInput(draft.tags_input).join('\0');
  const authDirty =
    draft.auth_mode !== inferNtfyAuthMode(channel) ||
    (draft.auth_mode === 'token' && isSecretFieldDirty(draft.token, true)) ||
    (draft.auth_mode === 'basic' &&
      (draft.username.trim() !== channel.username || isSecretFieldDirty(draft.password, false)));
  return (
    draft.name !== channel.name ||
    draft.enabled !== channel.enabled ||
    draft.server_url.trim() !== channel.server_url ||
    draft.topic.trim() !== channel.topic ||
    authDirty ||
    draft.title.trim() !== channel.title ||
    trimStr(draft.priority) !== String(channel.priority) ||
    draftTags !== serverTags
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
    result[draft.channel_id] = serverChannel
      ? isNotificationDraftDirty(serverChannel, draft)
      : true;
  }
  return result;
}
