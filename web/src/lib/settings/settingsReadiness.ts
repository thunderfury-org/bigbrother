import type {
  ConfigResponse,
  EditableConfigSection,
  IntegrationTestTarget,
} from '../api';
import {
  hasDriveCredentialsConfigured,
  type DriveAuthMap,
} from './driveDrafts';

export type SettingsGroupId = 'drives' | 'sources' | 'library' | 'messaging' | 'playback';
export type SettingsTabId = SettingsGroupId;
export type DriveModalTarget = 'new' | string;
export type ConfigSectionName = EditableConfigSection | 'console';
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
    label: '分享来源与解析',
    sublabel: '123 社区、115 解析',
    description: '配置 123 分享社区会话凭据与公开 115 分享链接解析限流策略',
    sections: ['pan1', 'pan115'],
  },
  {
    id: 'library',
    label: '媒体库与识别',
    sublabel: '路径、TMDB、OpenAI',
    description: '配置本地 STRM 根目录以及影片元数据解析',
    sections: ['library', 'tmdb', 'openai'],
  },
  {
    id: 'messaging',
    label: '消息与推送',
    sublabel: 'Telegram 机器人',
    description: '配置 Telegram 机器人接收来源与推送导入结果',
    sections: ['telegram'],
  },
  {
    id: 'playback',
    label: 'Emby 与本地服务',
    sublabel: 'STRM、通知、代理、控制台',
    description: '配置 STRM 重定向服务、Emby 联动与本机控制台信息',
    sections: ['media_server', 'emby', 'emby_proxy', 'console'],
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
  'pan115',
  'pan1',
  'tmdb',
  'openai',
  'telegram',
  'emby',
  'library',
]);

export function dirtySectionsInGroup(
  groupId: SettingsGroupId,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): EditableConfigSection[] {
  const group = SETTINGS_GROUPS.find((g) => g.id === groupId);
  if (!group) return [];
  return group.sections.filter(
    (sec): sec is EditableConfigSection => sec !== 'console' && Boolean(dirtyMap[sec]),
  );
}

export function pendingRestartLabel(section: string): string {
  switch (section) {
    case 'media_server':
      return 'Media Server';
    case 'emby_proxy':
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
    case 'pan1':
    case 'pan115':
      return 'sources';
    case 'library':
    case 'tmdb':
    case 'openai':
      return 'library';
    case 'telegram':
      return 'messaging';
    case 'media_server':
    case 'emby':
    case 'emby_proxy':
    case 'console':
      return 'playback';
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
  id: 'drives' | 'library' | 'tmdb' | 'telegram';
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
    let pendingAdapterCount = 0;

    for (const drive of enabledDrives) {
      // Interim ADR-0006 (#222): Quark LibraryGateway/DriveAuthSession lands in #222; never mark Quark ready yet.
      if (drive.provider === 'quark') {
        pendingAdapterCount += 1;
        continue;
      }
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
    } else if (unconfiguredCount > 0 || pendingAdapterCount > 0) {
      drivesTone = readyCount > 0 || pendingAdapterCount > 0 ? 'warn' : 'muted';
      if (readyCount > 0) {
        drivesStatus =
          pendingAdapterCount > 0
            ? `${readyCount}/${enabledDrives.length} 已就绪（含待接入网盘）`
            : `${readyCount}/${enabledDrives.length} 已就绪`;
      } else if (pendingAdapterCount > 0 && unconfiguredCount === 0) {
        drivesStatus = '待接入';
      } else {
        drivesStatus = '待配置';
      }
    } else if (enabledDrives.length === 1) {
      const onlySlot = driveAuthMap[enabledDrives[0].id];
      drivesTone = 'ok';
      drivesStatus = onlySlot?.status?.status === 'authorized' ? '已授权' : '已就绪';
    } else {
      drivesTone = 'ok';
      drivesStatus = `${enabledDrives.length} 个已就绪`;
    }
  }

  const libraryReady = config.sections.library.local_path.trim().length > 0;
  const tmdbReady = config.sections.tmdb.api_key.configured;
  const telegramReady = config.sections.telegram.bot_token.configured;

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
      group: 'library',
      anchorId: 'section-library',
    },
    {
      id: 'tmdb',
      label: 'TMDB',
      statusLabel: tmdbReady ? '已配置' : '待配置',
      tone: tmdbReady ? 'ok' : 'muted',
      required: true,
      group: 'library',
      anchorId: 'section-tmdb',
    },
    {
      id: 'telegram',
      label: 'Telegram',
      statusLabel: telegramReady ? '已配置' : '未启用',
      tone: telegramReady ? 'ok' : 'optional',
      required: false,
      group: 'messaging',
      anchorId: 'section-telegram',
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

const INTEGRATION_TEST_TARGETS: ReadonlySet<ConfigSectionName> = new Set<ConfigSectionName>([
  'pan1',
  'tmdb',
  'openai',
  'emby',
  'telegram',
]);

export function isIntegrationTestableSection(
  section: ConfigSectionName,
): section is IntegrationTestTarget {
  return INTEGRATION_TEST_TARGETS.has(section);
}

export function integrationDisplayName(target: IntegrationTestTarget): string {
  switch (target) {
    case 'pan1':
      return '123 分享社区';
    case 'tmdb':
      return 'TMDB';
    case 'openai':
      return 'OpenAI';
    case 'emby':
      return 'Emby 通知';
    case 'telegram':
      return 'Telegram 机器人';
  }
}
