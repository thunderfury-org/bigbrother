import type {
  BuiltinIntegrationTestTarget,
  ConfigResponse,
  EditableConfigSection,
  IntegrationTestTarget,
} from '../api';
import {
  hasDriveCredentialsConfigured,
  type DriveAuthMap,
} from './driveDrafts';

export type SettingsGroupId = 'drives' | 'sources' | 'notifications' | 'metadata' | 'media';
export type SettingsTabId = SettingsGroupId;
export type DriveModalTarget = 'new' | string;
export type ConfigSectionName = EditableConfigSection | 'media.emby.proxy' | 'console';
export type SectionReloadKind = 'live' | 'restart' | 'readonly';

export interface SettingsGroupMeta {
  id: SettingsGroupId;
  label: string;
  sublabel: string;
  description: string;
  sections: readonly ConfigSectionName[];
}

export const SETTINGS_GROUPS: readonly SettingsGroupMeta[] = [
  {
    id: 'drives',
    label: '媒体网盘',
    sublabel: '多网盘实例、优先级与授权',
    description: '统一管理 123 云盘、115 网盘与夸克网盘实例、目录映射及授权状态',
    sections: ['drives'],
  },
  {
    id: 'sources',
    label: '来源与解析',
    sublabel: 'Telegram、分享站点、链接解析',
    description: '管理 Telegram 入站消息源、多分享社区站点与公开分享链接解析限流策略',
    sections: ['sources.telegram', 'sources.sites', 'sources.parsers'],
  },
  {
    id: 'notifications',
    label: '通知渠道',
    sublabel: '多渠道推送与异步通知',
    description: '配置导入完成与系统异步通知推送渠道，支持多个 Telegram 与 ntfy 渠道并行发送',
    sections: ['notifications'],
  },
  {
    id: 'metadata',
    label: '识别与元数据',
    sublabel: 'TMDB、模型识别',
    description: '配置 TMDB 元数据检索与兼容接口的大模型标题解析参数',
    sections: ['metadata'],
  },
  {
    id: 'media',
    label: '媒体库与播放',
    sublabel: '路径、STRM 服务、Emby',
    description: '配置本地 STRM 根目录、STRM 重定向服务以及 Emby 通知、回调与播放代理',
    sections: ['media.local', 'media.server', 'media.emby', 'media.emby.proxy'],
  },
];

const VALID_GROUPS = new Set<SettingsGroupId>(SETTINGS_GROUPS.map((g) => g.id));

export function parseSettingsGroupParam(raw: string | null | undefined): SettingsGroupId {
  if (raw && VALID_GROUPS.has(raw as SettingsGroupId)) {
    return raw as SettingsGroupId;
  }
  return 'drives';
}

export interface SectionReloadBadge {
  kind: SectionReloadKind;
  label: string;
}

const HOT_RELOAD_SECTIONS: ReadonlySet<ConfigSectionName> = new Set<ConfigSectionName>([
  'drives',
  'sources.telegram',
  'sources.sites',
  'sources.parsers',
  'notifications',
  'metadata',
  'media.local',
  'media.emby',
]);

export function dirtySectionsInGroup(
  groupId: SettingsGroupId,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): EditableConfigSection[] {
  const group = SETTINGS_GROUPS.find((g) => g.id === groupId);
  if (!group) return [];
  return group.sections.filter(
    (sec): sec is EditableConfigSection =>
      sec !== 'console' && sec !== 'media.emby.proxy' && Boolean(dirtyMap[sec]),
  );
}

export function pendingRestartLabel(section: string): string {
  switch (section) {
    case 'media.server':
      return 'Media Server';
    case 'media.emby.proxy':
      return 'Emby 播放代理';
    case 'console':
      return 'Web 控制台';
    default:
      return section;
  }
}

export function sectionGroupId(section: string): SettingsGroupId | null {
  switch (section) {
    case 'drives':
      return 'drives';
    case 'sources.telegram':
    case 'sources.sites':
    case 'sources.parsers':
      return 'sources';
    case 'notifications':
      return 'notifications';
    case 'metadata':
      return 'metadata';
    case 'media.local':
    case 'media.server':
    case 'media.emby':
    case 'media.emby.proxy':
      return 'media';
    case 'console':
    default:
      return null;
  }
}

export function isHotReloadSection(section: ConfigSectionName): boolean {
  return HOT_RELOAD_SECTIONS.has(section);
}

export function sectionReloadBadge(
  section: ConfigSectionName,
  pendingRestartSections: readonly string[],
): SectionReloadBadge {
  if (section === 'console') {
    return { kind: 'readonly', label: '只读，需改配置文件重启' };
  }
  if (isHotReloadSection(section)) {
    return { kind: 'live', label: '即时生效' };
  }
  return {
    kind: 'restart',
    label: pendingRestartSections.includes(section) ? '待重启生效' : '需重启生效',
  };
}

export interface SectionSaveToast {
  kind: 'success' | 'warning';
  message: string;
}

export function saveSectionToast(
  section: EditableConfigSection,
  label: string,
  pendingRestartSections: readonly string[],
): SectionSaveToast {
  if (pendingRestartSections.includes(section)) {
    return {
      kind: 'warning',
      message: `已保存「${label}」配置，需重启 BigBrother 服务后生效`,
    };
  }
  if (section === 'media.emby' && pendingRestartSections.includes('media.emby.proxy')) {
    return {
      kind: 'warning',
      message: `已保存「${label}」配置；播放代理监听变更需重启 BigBrother 服务后生效`,
    };
  }
  if (isHotReloadSection(section)) {
    return {
      kind: 'success',
      message: `已保存「${label}」配置，已立即生效`,
    };
  }
  return {
    kind: 'success',
    message: `已保存「${label}」配置`,
  };
}

export type ReadinessTone = 'ok' | 'warn' | 'danger' | 'muted' | 'optional';

export interface ReadinessItem {
  id: 'drives' | 'library' | 'tmdb' | 'telegram_source' | 'notifications';
  label: string;
  statusLabel: string;
  tone: ReadinessTone;
  required: boolean;
  group: SettingsGroupId;
  anchorId: string;
}

export function computeReadinessItems(
  config: ConfigResponse,
  driveAuthMap: DriveAuthMap,
): ReadinessItem[] {
  const drives = config.sections.drives;
  const enabledDrives = drives.filter((d) => d.enabled);

  let drivesTone: ReadinessTone = 'muted';
  let drivesStatus = '待配置';

  if (drives.length === 0) {
    drivesTone = 'muted';
    drivesStatus = '待配置';
  } else if (enabledDrives.length === 0) {
    drivesTone = 'muted';
    drivesStatus = '未启用';
  } else {
    let expiredCount = 0;
    let unauthorizedCount = 0;
    let readyCount = 0;
    let unconfiguredCount = 0;

    for (const drive of enabledDrives) {
      const slot = driveAuthMap[drive.id];
      const authStatus = slot?.status?.status;
      if (authStatus === 'expired') {
        expiredCount += 1;
      } else if (authStatus === 'unauthorized') {
        unauthorizedCount += 1;
      } else if (authStatus === 'authorized') {
        readyCount += 1;
      } else if (authStatus === 'unconfigured') {
        unconfiguredCount += 1;
      } else if (hasDriveCredentialsConfigured(drive)) {
        readyCount += 1;
      } else {
        unconfiguredCount += 1;
      }
    }

    if (expiredCount > 0) {
      drivesTone = 'danger';
      drivesStatus = `${expiredCount} 个已过期`;
    } else if (unauthorizedCount > 0) {
      drivesTone = 'warn';
      drivesStatus = `${unauthorizedCount} 个待授权`;
    } else if (unconfiguredCount > 0) {
      drivesTone = readyCount > 0 ? 'warn' : 'muted';
      drivesStatus = readyCount > 0 ? `${readyCount}/${enabledDrives.length} 已就绪` : '待配置';
    } else if (enabledDrives.length === 1) {
      const onlySlot = driveAuthMap[enabledDrives[0].id];
      drivesTone = 'ok';
      drivesStatus = onlySlot?.status?.status === 'authorized' ? '已授权' : '已就绪';
    } else {
      drivesTone = 'ok';
      drivesStatus = `${enabledDrives.length} 个已就绪`;
    }
  }

  const libraryReady = config.sections.media.local_path.trim().length > 0;
  const tmdbReady = config.sections.metadata.tmdb.api_key.configured;
  const tgSource = config.sections.sources.telegram;
  let tgTone: ReadinessTone = 'optional';
  let tgStatus = '未启用';
  if (tgSource.enabled && tgSource.bot_token.configured) {
    tgTone = 'ok';
    tgStatus = '已启用';
  } else if (tgSource.enabled) {
    tgTone = 'warn';
    tgStatus = '待配置';
  } else if (tgSource.bot_token.configured) {
    tgTone = 'optional';
    tgStatus = '已停用';
  }

  const channels = config.sections.notifications;
  const enabledChannels = channels.filter((c) => c.enabled);
  let notifyTone: ReadinessTone = 'optional';
  let notifyStatus = '未配置';
  if (enabledChannels.length > 0) {
    notifyTone = 'ok';
    notifyStatus = `${enabledChannels.length} 个已启用`;
  } else if (channels.length > 0) {
    notifyTone = 'optional';
    notifyStatus = '已停用';
  }

  return [
    {
      id: 'drives',
      label: '媒体网盘',
      statusLabel: drivesStatus,
      tone: drivesTone,
      required: true,
      group: 'drives',
      anchorId: 'section-drives',
    },
    {
      id: 'library',
      label: '媒体库路径',
      statusLabel: libraryReady ? '已配置' : '待配置',
      tone: libraryReady ? 'ok' : 'muted',
      required: true,
      group: 'media',
      anchorId: 'section-media-local',
    },
    {
      id: 'tmdb',
      label: 'TMDB',
      statusLabel: tmdbReady ? '已配置' : '待配置',
      tone: tmdbReady ? 'ok' : 'muted',
      required: true,
      group: 'metadata',
      anchorId: 'section-metadata',
    },
    {
      id: 'telegram_source',
      label: '消息源',
      statusLabel: tgStatus,
      tone: tgTone,
      required: false,
      group: 'sources',
      anchorId: 'section-sources-telegram',
    },
    {
      id: 'notifications',
      label: '通知渠道',
      statusLabel: notifyStatus,
      tone: notifyTone,
      required: false,
      group: 'notifications',
      anchorId: 'section-notifications',
    },
  ];
}

export interface GroupIndicator {
  tone: 'danger' | 'dirty' | 'warn' | 'ok';
  title: string;
}

export function computeGroupIndicator(
  groupId: SettingsGroupId,
  config: ConfigResponse | null,
  driveAuthMap: DriveAuthMap,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): GroupIndicator | null {
  const enabledDrives = config ? config.sections.drives.filter((d) => d.enabled) : [];
  if (
    groupId === 'drives' &&
    enabledDrives.some((d) => driveAuthMap[d.id]?.status?.status === 'expired')
  ) {
    return { tone: 'danger', title: '存在网盘令牌已过期' };
  }
  if (dirtySectionsInGroup(groupId, dirtyMap).length > 0) {
    return { tone: 'dirty', title: '存在未保存更改' };
  }
  if (
    groupId === 'drives' &&
    enabledDrives.some((d) => driveAuthMap[d.id]?.status?.status === 'unauthorized')
  ) {
    return { tone: 'warn', title: '存在网盘尚未授权' };
  }
  if (
    config &&
    config.pending_restart_sections.some((sec) => sectionGroupId(sec) === groupId)
  ) {
    return { tone: 'warn', title: '存在待重启生效的变更' };
  }
  return null;
}

const BUILTIN_TEST_TARGETS: ReadonlySet<string> = new Set<BuiltinIntegrationTestTarget>([
  'sources.telegram',
  'tmdb',
  'llm',
  'emby',
]);

export function isIntegrationTestableSection(
  target: string,
): target is BuiltinIntegrationTestTarget {
  return BUILTIN_TEST_TARGETS.has(target);
}

export function integrationDisplayName(target: IntegrationTestTarget): string {
  switch (target) {
    case 'sources.telegram':
      return 'Telegram 消息源';
    case 'tmdb':
      return 'TMDB';
    case 'llm':
      return 'LLM 模型解析';
    case 'emby':
      return 'Emby 服务';
    default:
      if (target.startsWith('site:')) {
        return '分享社区站点';
      }
      if (target.startsWith('notification:')) {
        return '通知渠道';
      }
      return target;
  }
}
