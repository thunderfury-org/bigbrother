import { describe, expect, test } from 'vitest';
import {
  ApiError,
  type ConfigResponse,
  type DriveConfigView,
  type NtfyNotificationChannelView,
} from './api';
import { parseIntegerValue } from './settings/validation';
import {
  SETTINGS_GROUPS,
  buildAllDrafts,
  buildDrivePatchFromDraft,
  buildEmbyWebhookCallbackUrl,
  buildNotificationPatchFromDraft,
  cancelSecretClear,
  computeDirtyDrives,
  computeDirtySections,
  computeGroupIndicator,
  computeReadinessItems,
  createEmptyDriveDraft,
  createEmptyNotificationDraft,
  createSecretFieldState,
  driveAuthActionLabel,
  driveAuthStatusMeta,
  driveAuthSummaryBanner,
  driveProviderLabel,
  formatDriveTimestamp,
  formatIntegrationCheckDetails,
  generateWebhookToken,
  hasAnyDirtySection,
  integrationDisplayName,
  isCreateDriveDraftDirty,
  isCreateNotificationDraftDirty,
  isHotReloadSection,
  isIntegrationTestableSection,
  isNotificationDraftDirty,
  isSecretFieldDirty,
  markSecretClear,
  moveDriveOrder,
  notificationDraftFromView,
  notificationProviderLabel,
  parseConfigApiError,
  parseDriveAuthApiError,
  parseIntegrationCheckError,
  parseNtfyTagsInput,
  parseSettingsGroupParam,
  pendingRestartLabel,
  saveSectionToast,
  secretPlaceholder,
  secretStatusBadgeParts,
  sectionGroupId,
  sectionReloadBadge,
  setSecretInput,
  sortDrivesForDisplay,
  suggestDriveId,
  suggestDriveName,
  suggestNextDrivePriority,
  suggestNotificationId,
  suggestNotificationName,
  toSecretUpdate,
  validateNewDriveId,
  validateNotificationDraftClient,
  type ConfigSectionName,
  type DriveAuthMap,
} from './settingsState';

function makeConfigResponse(overrides?: Partial<ConfigResponse>): ConfigResponse {
  const unconfigured = { configured: false, preview: null };
  const base: ConfigResponse = {
    config_path: '/tmp/data/config/config.yaml',
    pending_restart_sections: [],
    readonly_sections: ['console'],
    sections: {
      drives: [
        {
          id: 'pan123-main',
          name: '主 123 网盘',
          provider: 'pan123',
          enabled: true,
          priority: 200,
          remote_path: '/Media',
          username: '13800000000',
          password: { configured: true, preview: null },
          auth_server_base_url: 'https://api.oplist.org',
        },
        {
          id: 'pan115-main',
          name: '115 备份库',
          provider: 'pan115',
          enabled: true,
          priority: 100,
          remote_path: '/Video115',
          client_id: 'client-115',
          refresh_token: { configured: true, preview: 'rt-1...8888' },
          cookie: { configured: false, preview: null },
        },
        {
          id: 'quark-main',
          name: '夸克盘',
          provider: 'quark',
          enabled: false,
          priority: 50,
          remote_path: '/Quark',
          cookie: { configured: false, preview: null },
          refresh_token: { configured: false, preview: null },
          device_id: '',
          tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
        },
      ],
      sources: {
        telegram: { enabled: false, bot_token: unconfigured, user_id: 0, api_url: null },
        sites: [
          {
            id: 'pan1-main',
            name: '123 分享社区',
            provider: 'pan1',
            enabled: true,
            base_url: 'https://123panfx.com',
            cookie: unconfigured,
            reply_message: '',
          },
        ],
        parsers: {
          pan115: { request_interval_ms: 1500 },
        },
      },
      notifications: [
        {
          id: 'tg-main',
          name: '主推送',
          provider: 'telegram',
          enabled: false,
          use_source_bot: true,
          bot_token: unconfigured,
          chat_id: 0,
          api_url: null,
        },
      ],
      metadata: {
        tmdb: { api_key: { configured: true, preview: 'tmdb...9999' } },
        llm: { api_key: unconfigured, base_url: '', model: '' },
      },
      media: {
        local_path: '/data/strm',
        server: {
          host: '127.0.0.1',
          port: 3100,
          advertise_base_url: null,
          effective_advertise_base_url: 'http://127.0.0.1:3100',
          strm_path_prefix: '/d',
        },
        emby: {
          server_url: null,
          api_key: unconfigured,
          notify: {
            enable: false,
            path_mapping: { local_prefix: '', emby_prefix: '' },
          },
          proxy: {
            enable: false,
            host: '127.0.0.1',
            port: 8097,
          },
          webhook: {
            enable: false,
            token: unconfigured,
          },
        },
      },
      console: { enable: true, host: '127.0.0.1', port: 3200, readonly: true },
    },
  };
  return { ...base, ...overrides };
}

describe('secret field tri-state helpers', () => {
  test('starts in keep mode without plaintext input', () => {
    const state = createSecretFieldState({ configured: true, preview: 'sk-1...abcd' });
    expect(toSecretUpdate(state)).toEqual({ action: 'keep' });
    expect(isSecretFieldDirty(state)).toBe(false);
    expect(secretPlaceholder(state)).toBe('已配置，留空保持不变');
    expect(secretStatusBadgeParts(state)).toEqual({
      tone: 'configured',
      label: '已配置',
      preview: 'sk-1...abcd',
    });
  });

  test('password kind never shows preview and preserves whitespace when untrimmed', () => {
    const state = createSecretFieldState({ configured: true, preview: null });
    expect(secretPlaceholder(state, 'password')).toBe('已配置密码，留空保持不变');
    expect(secretStatusBadgeParts(state, 'password')).toEqual({
      tone: 'configured',
      label: '已配置',
      preview: null,
    });

    const withSpaces = setSecretInput(state, '  pass  ');
    expect(isSecretFieldDirty(withSpaces, false)).toBe(true);
    expect(toSecretUpdate(withSpaces, false)).toEqual({ action: 'set', value: '  pass  ' });

    const onlySpaces = setSecretInput(state, '   ');
    expect(isSecretFieldDirty(onlySpaces, true)).toBe(false);
    expect(isSecretFieldDirty(onlySpaces, false)).toBe(true);
    expect(toSecretUpdate(onlySpaces, true)).toEqual({ action: 'keep' });
  });

  test('markSecretClear -> cancelSecretClear -> typing new value transitions cleanly', () => {
    const initial = createSecretFieldState({ configured: true, preview: 'abc...xyz' });
    const cleared = markSecretClear(initial);
    expect(isSecretFieldDirty(cleared)).toBe(true);
    expect(toSecretUpdate(cleared)).toEqual({ action: 'clear' });
    expect(secretPlaceholder(cleared)).toBe('保存后将清空当前值');

    const cancelled = cancelSecretClear(cleared);
    expect(isSecretFieldDirty(cancelled)).toBe(false);
    expect(toSecretUpdate(cancelled)).toEqual({ action: 'keep' });

    const typedAfterClear = setSecretInput(cleared, 'new-secret-value');
    expect(typedAfterClear.pendingClear).toBe(false);
    expect(isSecretFieldDirty(typedAfterClear)).toBe(true);
    expect(toSecretUpdate(typedAfterClear)).toEqual({ action: 'set', value: 'new-secret-value' });
    expect(secretPlaceholder(typedAfterClear)).toBe('已输入新值');
  });

  test('unconfigured state uses natural placeholder and empty badge', () => {
    const empty = createSecretFieldState({ configured: false, preview: null });
    expect(secretPlaceholder(empty)).toBe('输入新值，留空保持不变');
    expect(secretStatusBadgeParts(empty)).toEqual({
      tone: 'empty',
      label: '未配置',
      preview: null,
    });
  });
});

describe('parseConfigApiError', () => {
  test('parses structured validation error JSON', () => {
    const err = new ApiError(
      400,
      JSON.stringify({
        error: 'port: 端口必须在 1 到 65535 之间',
        errors: [
          { field: 'port', message: '端口必须在 1 到 65535 之间' },
          { field: 'strm_path_prefix', message: '必须以 / 开头' },
        ],
      }),
    );

    expect(parseConfigApiError(err)).toEqual({
      summary: 'port: 端口必须在 1 到 65535 之间',
      fieldErrors: {
        port: '端口必须在 1 到 65535 之间',
        strm_path_prefix: '必须以 / 开头',
      },
    });
  });

  test('falls back cleanly for plain text error bodies', () => {
    const err = new ApiError(503, 'config service not available');
    expect(parseConfigApiError(err)).toEqual({
      summary: 'config service not available',
      fieldErrors: {},
    });
  });
});

describe('section labels, groups, and URL params', () => {
  test('drives and sources groups expose clear domain labels and sublabels', () => {
    const drivesGroup = SETTINGS_GROUPS.find((g) => g.id === 'drives');
    const sourcesGroup = SETTINGS_GROUPS.find((g) => g.id === 'sources');
    expect(drivesGroup?.label).toBe('媒体网盘');
    expect(drivesGroup?.sublabel).toBe('多网盘实例、优先级与授权');
    expect(sourcesGroup?.label).toBe('来源与解析');
    expect(sourcesGroup?.sublabel).toBe('Telegram、分享站点、链接解析');
  });

  test('maps restart sections and 5 domain groups consistently', () => {
    expect(pendingRestartLabel('media.server')).toBe('Media Server');
    expect(pendingRestartLabel('media.emby.proxy')).toBe('Emby 播放代理');
    expect(pendingRestartLabel('console')).toBe('Web 控制台');

    expect(sectionGroupId('drives')).toBe('drives');
    expect(sectionGroupId('sources.telegram')).toBe('sources');
    expect(sectionGroupId('sources.sites')).toBe('sources');
    expect(sectionGroupId('sources.parsers')).toBe('sources');
    expect(sectionGroupId('notifications')).toBe('notifications');
    expect(sectionGroupId('metadata')).toBe('metadata');
    expect(sectionGroupId('media.local')).toBe('media');
    expect(sectionGroupId('media.server')).toBe('media');
    expect(sectionGroupId('media.emby')).toBe('media');
    expect(sectionGroupId('media.emby.proxy')).toBe('media');
    expect(sectionGroupId('console')).toBeNull();
    expect(sectionGroupId('unknown')).toBeNull();
  });

  test('parseSettingsGroupParam accepts valid ids and defaults invalid values to drives', () => {
    expect(parseSettingsGroupParam('drives')).toBe('drives');
    expect(parseSettingsGroupParam('sources')).toBe('sources');
    expect(parseSettingsGroupParam('notifications')).toBe('notifications');
    expect(parseSettingsGroupParam('metadata')).toBe('metadata');
    expect(parseSettingsGroupParam('media')).toBe('media');
    expect(parseSettingsGroupParam('library')).toBe('drives');
    expect(parseSettingsGroupParam(null)).toBe('drives');
    expect(parseSettingsGroupParam(undefined)).toBe('drives');
    expect(parseSettingsGroupParam('')).toBe('drives');
    expect(parseSettingsGroupParam('unknown')).toBe('drives');
  });

  test('classifies live-reload, restart-required, and readonly config sections', () => {
    const hotSections: ConfigSectionName[] = [
      'drives',
      'sources.telegram',
      'sources.sites',
      'sources.parsers',
      'notifications',
      'metadata',
      'media.local',
      'media.emby',
    ];
    for (const sec of hotSections) {
      expect(isHotReloadSection(sec)).toBe(true);
      expect(sectionReloadBadge(sec, [])).toEqual({
        kind: 'live',
        label: '即时生效',
      });
    }

    const restartSections: ConfigSectionName[] = ['media.server', 'media.emby.proxy'];
    for (const sec of restartSections) {
      expect(isHotReloadSection(sec)).toBe(false);
      expect(sectionReloadBadge(sec, [])).toEqual({
        kind: 'restart',
        label: '需重启生效',
      });
      expect(sectionReloadBadge(sec, [sec])).toEqual({
        kind: 'restart',
        label: '待重启生效',
      });
    }

    expect(isHotReloadSection('console')).toBe(false);
    expect(sectionReloadBadge('console', [])).toEqual({
      kind: 'readonly',
      label: '只读，需改配置文件重启',
    });
  });

  test('computes save toast semantics across hot-reload, pending-restart, and media.emby.proxy partial restart', () => {
    expect(saveSectionToast('drives', '多网盘来源', [])).toEqual({
      kind: 'success',
      message: '已保存「多网盘来源」配置，已立即生效',
    });
    expect(saveSectionToast('media.server', 'Media Server', ['media.server'])).toEqual({
      kind: 'warning',
      message: '已保存「Media Server」配置，需重启 BigBrother 服务后生效',
    });
    expect(saveSectionToast('media.emby', 'Emby 联动与代理', ['media.emby.proxy'])).toEqual({
      kind: 'warning',
      message: '已保存「Emby 联动与代理」配置；播放代理监听变更需重启 BigBrother 服务后生效',
    });
    expect(saveSectionToast('media.emby', 'Emby 联动与代理', [])).toEqual({
      kind: 'success',
      message: '已保存「Emby 联动与代理」配置，已立即生效',
    });
  });
});

describe('multi-drive draft helpers, sorting, ordering, and patch building', () => {
  test('provides natural provider labels, unique id suggestions, and priority ordering', () => {
    expect(driveProviderLabel('pan123')).toBe('123 云盘');
    expect(driveProviderLabel('pan115')).toBe('115 网盘');
    expect(driveProviderLabel('quark')).toBe('夸克网盘');

    expect(suggestDriveId('pan123', [])).toBe('pan123-main');
    expect(suggestDriveId('pan123', ['pan123-main'])).toBe('pan123-2');
    expect(suggestDriveId('quark', ['pan123-main', 'quark-main', 'quark-2'])).toBe('quark-3');

    expect(suggestDriveName('pan115', [])).toBe('115 网盘');
    expect(suggestDriveName('pan115', [{ provider: 'pan115' }])).toBe('115 网盘 2');
    expect(suggestNextDrivePriority([])).toBe(100);
    expect(suggestNextDrivePriority([{ priority: 200 }, { priority: 100 }])).toBe(90);

    expect(validateNewDriveId('', [])).toContain('不能为空');
    expect(validateNewDriveId('reorder', [])).toContain('reorder');
    expect(validateNewDriveId('pan123-main', ['pan123-main'])).toContain('已存在');
    expect(validateNewDriveId('bad id!', [])).toContain('字母');
    expect(validateNewDriveId('pan115_backup-1', ['pan123-main'])).toBeNull();
  });

  test('sortDrivesForDisplay sorts descending by priority and moveDriveOrder swaps neighbors', () => {
    const drives: DriveConfigView[] = [
      {
        id: 'quark-low',
        name: '夸克',
        provider: 'quark',
        enabled: true,
        priority: 10,
        remote_path: '/Q',
        cookie: { configured: false, preview: null },
        refresh_token: { configured: false, preview: null },
        device_id: '',
        tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
      },
      {
        id: 'pan123-high',
        name: '123',
        provider: 'pan123',
        enabled: true,
        priority: 200,
        remote_path: '/M',
        username: 'u',
        password: { configured: false, preview: null },
        auth_server_base_url: 'https://api.oplist.org',
      },
      {
        id: 'pan115-mid',
        name: '115',
        provider: 'pan115',
        enabled: true,
        priority: 100,
        remote_path: '/V',
        client_id: 'cid',
        refresh_token: { configured: false, preview: null },
        cookie: { configured: false, preview: null },
      },
    ];

    const sorted = sortDrivesForDisplay(drives);
    expect(sorted.map((d) => d.id)).toEqual(['pan123-high', 'pan115-mid', 'quark-low']);

    expect(moveDriveOrder(['pan123-high', 'pan115-mid', 'quark-low'], 0, 'up')).toBeNull();
    expect(moveDriveOrder(['pan123-high', 'pan115-mid', 'quark-low'], 2, 'down')).toBeNull();
    expect(moveDriveOrder(['pan123-high', 'pan115-mid', 'quark-low'], 1, 'up')).toEqual([
      'pan115-mid',
      'pan123-high',
      'quark-low',
    ]);
    expect(moveDriveOrder(['pan123-high', 'pan115-mid', 'quark-low'], 0, 'down')).toEqual([
      'pan115-mid',
      'pan123-high',
      'quark-low',
    ]);
  });

  test('buildDrivePatchFromDraft emits clean provider-specific payloads with secret tri-state', () => {
    const pan115Draft = createEmptyDriveDraft('pan115', []);
    pan115Draft.drive_id = 'pan115-main';
    pan115Draft.name = '115 主库';
    pan115Draft.remote_path = '/Media115';
    pan115Draft.client_id = 'cid-123';
    pan115Draft.refresh_token = setSecretInput(pan115Draft.refresh_token, '  rt-new  ');
    pan115Draft.cookie = setSecretInput(pan115Draft.cookie, ' UID=1; CID=2 ');

    const createPatch = buildDrivePatchFromDraft(pan115Draft, true);
    expect(createPatch).toEqual({
      id: 'pan115-main',
      name: '115 主库',
      provider: 'pan115',
      enabled: true,
      priority: 100,
      remote_path: '/Media115',
      client_id: 'cid-123',
      refresh_token: { action: 'set', value: 'rt-new' },
      cookie: { action: 'set', value: 'UID=1; CID=2' },
    });
    expect('auth_server_base_url' in createPatch).toBe(false);
    expect('username' in createPatch).toBe(false);

    const quarkDraft = createEmptyDriveDraft('quark', []);
    quarkDraft.drive_id = 'quark-main';
    quarkDraft.name = '夸克';
    quarkDraft.remote_path = '/Quark';
    quarkDraft.cookie = markSecretClear(
      createSecretFieldState({ configured: true, preview: 'ck...1234' }),
    );
    expect(buildDrivePatchFromDraft(quarkDraft, false)).toEqual({
      name: '夸克',
      provider: 'quark',
      enabled: true,
      priority: 100,
      remote_path: '/Quark',
      cookie: { action: 'clear' },
      refresh_token: { action: 'keep' },
      device_id: '',
      tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
    });
  });

  test('isCreateDriveDraftDirty only flags when operator enters meaningful draft fields', () => {
    const blank = createEmptyDriveDraft('quark', []);
    expect(isCreateDriveDraftDirty(blank)).toBe(false);
    blank.remote_path = '/Media';
    expect(isCreateDriveDraftDirty(blank)).toBe(true);
  });
});

describe('dirty section detection across multi-drive and static sections', () => {
  test('detects per-drive edits independently and merges into dirtySections.drives', () => {
    const config = makeConfigResponse();
    const drafts = buildAllDrafts(config);

    expect(hasAnyDirtySection(computeDirtySections(config, drafts))).toBe(false);
    expect(hasAnyDirtySection(computeDirtySections(null, drafts))).toBe(false);
    expect(computeDirtyDrives(config, drafts.drives)).toEqual({
      'pan123-main': false,
      'pan115-main': false,
      'quark-main': false,
    });

    // Editing pan115 only marks pan115-main dirty, leaving pan123-main clean
    const pan115Draft = drafts.drives.find((d) => d.drive_id === 'pan115-main')!;
    pan115Draft.client_id = 'updated-client-id';
    expect(computeDirtyDrives(config, drafts.drives)).toEqual({
      'pan123-main': false,
      'pan115-main': true,
      'quark-main': false,
    });
    expect(computeDirtySections(config, drafts).drives).toBe(true);

    // Editing pan115 cookie also marks pan115-main dirty independently
    pan115Draft.client_id = 'client-115';
    expect(computeDirtySections(config, drafts).drives).toBe(false);
    pan115Draft.cookie = setSecretInput(pan115Draft.cookie, 'UID=1');
    expect(computeDirtyDrives(config, drafts.drives)['pan115-main']).toBe(true);
    pan115Draft.cookie = setSecretInput(pan115Draft.cookie, '');
    expect(computeDirtySections(config, drafts).drives).toBe(false);

    // Password on pan123 preserves untrimmed spaces
    const pan123Draft = drafts.drives.find((d) => d.drive_id === 'pan123-main')!;
    pan123Draft.password = setSecretInput(pan123Draft.password, '   ');
    expect(computeDirtyDrives(config, drafts.drives)['pan123-main']).toBe(true);
    expect(computeDirtySections(config, drafts).drives).toBe(true);
    pan123Draft.password = setSecretInput(pan123Draft.password, '');

    // Open dirty create-drive draft marks drives dirty
    expect(computeDirtySections(config, drafts, true).drives).toBe(true);

    // Non-drive normalization checks remain intact
    drafts.media_server.advertise_base_url = '   ';
    expect(computeDirtySections(config, drafts)['media.server']).toBe(false);
    drafts.media_server.port = ' 3100 ';
    expect(computeDirtySections(config, drafts)['media.server']).toBe(false);
    (drafts.sources_parsers as { request_interval_ms: string | number }).request_interval_ms = 1500;
    expect(computeDirtySections(config, drafts)['sources.parsers']).toBe(false);
    (drafts.sources_parsers as { request_interval_ms: string | number }).request_interval_ms = 2500;
    expect(computeDirtySections(config, drafts)['sources.parsers']).toBe(true);
    drafts.sources_parsers.request_interval_ms = '1500';

    drafts.notifications[0].chat_id = '-100999';
    expect(computeDirtySections(config, drafts).notifications).toBe(true);
    drafts.notifications[0].chat_id = '0';

    drafts.metadata.llm_model = 'gpt-4o-mini';
    expect(computeDirtySections(config, drafts).metadata).toBe(true);
  });
});

describe('multi-drive readiness bar, banners, and sidebar indicators', () => {
  test('aggregates readiness across all enabled drives including pan115/quark credential fallback', () => {
    const config = makeConfigResponse();
    const authMap: DriveAuthMap = {
      'pan123-main': {
        loading: false,
        status: {
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: false,
          last_check: null,
        },
        error: '',
        unsupported: false,
        busyAction: null,
      },
      'pan115-main': {
        loading: false,
        status: {
          credentials_configured: true,
          status: 'authorized',
          expires_at: '2027-01-01T00:00:00Z',
          has_refresh_token: true,
          has_cookie: true,
          last_check: null,
        },
        error: '',
        unsupported: false,
        busyAction: null,
      },
    };

    // Both enabled drives (pan123 authorized + pan115 authorized) -> drives ok
    const readyItems = computeReadinessItems(config, authMap);
    expect(readyItems.find((i) => i.id === 'drives')).toEqual({
      id: 'drives',
      label: '媒体网盘',
      statusLabel: '2 个已就绪',
      tone: 'ok',
      required: true,
      group: 'drives',
      anchorId: 'section-drives',
    });

    // If pan123 is expired -> danger overrides
    const expiredItems = computeReadinessItems(config, {
      ...authMap,
      'pan123-main': {
        ...authMap['pan123-main'],
        status: {
          credentials_configured: true,
          status: 'expired',
          expires_at: '2025-01-01T00:00:00Z',
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        },
      },
    });
    expect(expiredItems.find((i) => i.id === 'drives')).toMatchObject({
      tone: 'danger',
      statusLabel: '1 个已过期',
    });

    // If no drives enabled -> muted
    const disabledConfig = makeConfigResponse();
    disabledConfig.sections.drives = disabledConfig.sections.drives.map((d) => ({
      ...d,
      enabled: false,
    }));
    expect(computeReadinessItems(disabledConfig, {}).find((i) => i.id === 'drives')).toMatchObject({
      tone: 'muted',
      statusLabel: '未启用',
    });

    // Quark drives with saved credentials participate in standard readiness aggregation (#222)
    const quarkOnlyConfig = makeConfigResponse();
    quarkOnlyConfig.sections.drives = [
      {
        id: 'quark-main',
        name: '夸克网盘',
        provider: 'quark',
        enabled: true,
        priority: 80,
        remote_path: '/Quark',
        cookie: { configured: true, preview: '••••1234' },
        refresh_token: { configured: false, preview: null },
        device_id: '',
        tv_auth_server_base_url: 'http://api.extscreen.com/quarkdrive',
      },
    ];
    expect(computeReadinessItems(quarkOnlyConfig, {}).find((i) => i.id === 'drives')).toMatchObject({
      tone: 'ok',
      statusLabel: '已就绪',
    });
  });

  test('aggregates top attention banner and sidebar group indicators with danger > dirty > warn priority', () => {
    const config = makeConfigResponse({ pending_restart_sections: ['media.emby.proxy'] });
    const drafts = buildAllDrafts(config);
    const cleanDirty = computeDirtySections(config, drafts);

    expect(computeGroupIndicator('media', config, {}, cleanDirty)).toEqual({
      tone: 'warn',
      title: '存在待重启生效的变更',
    });
    expect(computeGroupIndicator('drives', config, {}, cleanDirty)).toBeNull();

    const unauthorizedMap: DriveAuthMap = {
      'pan123-main': {
        loading: false,
        status: {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        },
        error: '',
        unsupported: false,
        busyAction: null,
      },
    };
    expect(computeGroupIndicator('drives', config, unauthorizedMap, cleanDirty)).toEqual({
      tone: 'warn',
      title: '存在网盘尚未授权',
    });
    expect(driveAuthSummaryBanner(config.sections.drives, unauthorizedMap)).toMatchObject({
      tone: 'warn',
      title: '1 个网盘尚未完成授权：主 123 网盘',
    });

    drafts.sources_sites[0].reply_message = 'edited';
    drafts.drives[0].remote_path = '/Other';
    const withDirtyDrives = computeDirtySections(config, drafts);
    expect(computeGroupIndicator('sources', config, unauthorizedMap, withDirtyDrives)).toEqual({
      tone: 'dirty',
      title: '存在未保存更改',
    });
    expect(computeGroupIndicator('drives', config, unauthorizedMap, withDirtyDrives)).toEqual({
      tone: 'dirty',
      title: '存在未保存更改',
    });

    const expiredMap: DriveAuthMap = {
      'pan123-main': {
        ...unauthorizedMap['pan123-main'],
        status: {
          credentials_configured: true,
          status: 'expired',
          expires_at: '2025-01-01T00:00:00Z',
          has_refresh_token: false,
          has_cookie: false,
          last_check: null,
        },
      },
    };
    expect(computeGroupIndicator('drives', config, expiredMap, withDirtyDrives)).toEqual({
      tone: 'danger',
      title: '存在网盘令牌已过期',
    });
    expect(driveAuthSummaryBanner(config.sections.drives, expiredMap)).toMatchObject({
      tone: 'danger',
      title: '1 个网盘访问令牌已过期：主 123 网盘',
    });
  });
});

describe('per-drive auth state helpers', () => {
  test('maps status labels, action labels, and detects unsupported OAuth 400 cleanly', () => {
    expect(driveAuthStatusMeta('unconfigured')).toEqual({ label: '未配置', tone: 'muted' });
    expect(driveAuthStatusMeta('unauthorized')).toEqual({ label: '未授权', tone: 'warn' });
    expect(driveAuthStatusMeta('authorized')).toEqual({ label: '已授权', tone: 'ok' });
    expect(driveAuthStatusMeta('expired')).toEqual({ label: '已过期', tone: 'danger' });

    expect(driveAuthActionLabel('test')).toBe('测试连接');
    expect(driveAuthActionLabel('reauthorize')).toBe('重新授权');
    expect(formatDriveTimestamp(null)).toBe('—');

    const unsupportedErr = new ApiError(
      400,
      "drive 'quark-main' provider 'quark' does not support OAuth auth session",
    );
    expect(parseDriveAuthApiError(unsupportedErr)).toEqual({
      message: "drive 'quark-main' provider 'quark' does not support OAuth auth session",
      driveAuth: null,
      unsupported: true,
    });
  });

  test('parseDriveAuthApiError extracts message and updated drive_auth snapshot', () => {
    const snapshot = {
      credentials_configured: true,
      status: 'unauthorized' as const,
      expires_at: null,
      has_refresh_token: false,
      has_cookie: false,
      last_check: {
        action: 'test' as const,
        ok: false,
        checked_at: '2026-12-14T07:00:00Z',
        message: '连接测试失败',
        error: 'unauthorized: invalid token',
        root_entry_count: null,
      },
    };
    const err = new ApiError(
      401,
      JSON.stringify({
        error: 'unauthorized: invalid token',
        drive_auth: snapshot,
      }),
    );

    expect(parseDriveAuthApiError(err)).toEqual({
      message: 'unauthorized: invalid token',
      driveAuth: snapshot,
      unsupported: false,
    });
    expect(parseDriveAuthApiError(new ApiError(503, 'unavailable'))).toEqual({
      message: 'unavailable',
      driveAuth: null,
      unsupported: false,
    });
  });
});

describe('integration connectivity state helpers', () => {
  test('isIntegrationTestableSection and integrationDisplayName identify builtin and scoped targets', () => {
    expect(isIntegrationTestableSection('sources.telegram')).toBe(true);
    expect(isIntegrationTestableSection('tmdb')).toBe(true);
    expect(isIntegrationTestableSection('llm')).toBe(true);
    expect(isIntegrationTestableSection('emby')).toBe(true);
    expect(isIntegrationTestableSection('drives')).toBe(false);
    expect(isIntegrationTestableSection('console')).toBe(false);

    expect(integrationDisplayName('sources.telegram')).toBe('Telegram 消息源');
    expect(integrationDisplayName('tmdb')).toBe('TMDB');
    expect(integrationDisplayName('llm')).toBe('LLM 模型解析');
    expect(integrationDisplayName('emby')).toBe('Emby 服务');
    expect(integrationDisplayName('site:pan1-main')).toBe('分享社区站点');
    expect(integrationDisplayName('notification:tg-main')).toBe('通知渠道');
  });

  test('parseIntegrationCheckError extracts structured check result and plain fallbacks', () => {
    const structured = {
      target: 'sources.telegram' as const,
      ok: false,
      checked_at: '2026-12-14T08:00:00Z',
      message: '鉴权失败',
      details: null,
      error: 'unauthorized: Telegram 认证失败',
    };
    const err = new ApiError(401, JSON.stringify(structured));
    expect(parseIntegrationCheckError(err)).toEqual({
      message: 'unauthorized: Telegram 认证失败',
      result: structured,
    });

    const plain = new ApiError(503, 'integration check service not available');
    expect(parseIntegrationCheckError(plain)).toEqual({
      message: 'integration check service not available',
      result: null,
    });
  });

  test('formatIntegrationCheckDetails renders detail chips for pan1, llm, emby, and telegram', () => {
    expect(formatIntegrationCheckDetails(null)).toEqual([]);
    expect(formatIntegrationCheckDetails({ kind: 'pan1', uid: 25729 })).toEqual(['UID: 25729']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'llm',
        model: 'gpt-4o-mini',
        listed_models_count: 12,
        model_listed: true,
      }),
    ).toEqual(['模型: gpt-4o-mini', '可用列表: 12 个', '模型在列']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'emby',
        server_name: 'Home Emby',
        version: '4.8.10.0',
        notify_enabled: false,
      }),
    ).toEqual(['服务: Home Emby', '版本: 4.8.10.0', '增量通知: 未启用']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'telegram',
        bot_id: 42,
        username: 'demo_bot',
        first_name: 'Demo Bot',
      }),
    ).toEqual(['@demo_bot', 'Demo Bot', 'Bot ID: 42']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'ntfy',
        server_url: 'https://ntfy.example.com/app',
        topic: 'media-alerts',
        message_id: 'msg-99',
      }),
    ).toEqual(['主题: media-alerts', '服务: https://ntfy.example.com/app', '消息 ID: msg-99']);
  });
});

describe('ntfy notification draft helpers', () => {
  const tokenView: NtfyNotificationChannelView = {
    id: 'ntfy-main',
    name: 'ntfy 通知',
    enabled: true,
    provider: 'ntfy',
    server_url: 'https://ntfy.example.com/ntfy',
    topic: 'media-alerts',
    token: { configured: true, preview: 'tk_1...7890' },
    username: '',
    password: { configured: false, preview: null },
    title: 'BigBrother',
    priority: 4,
    tags: ['movie', 'done'],
  };

  test('suggests ids and names for ntfy channels', () => {
    expect(notificationProviderLabel('ntfy')).toBe('ntfy 通知');
    expect(suggestNotificationId('ntfy', ['tg-main'])).toBe('ntfy-main');
    expect(suggestNotificationId('ntfy', ['tg-main', 'ntfy-main'])).toBe('ntfy-2');
    expect(suggestNotificationName('ntfy', [])).toBe('ntfy 通知');
    expect(suggestNotificationName('ntfy', [{ provider: 'ntfy' }])).toBe('ntfy 通知 2');
  });

  test('handles draft dirtiness, tag parsing, and auth mode switching credential cleanup', () => {
    const empty = createEmptyNotificationDraft('ntfy', []);
    expect(empty.channel_id).toBe('ntfy-main');
    expect(empty.name).toBe('ntfy 通知');
    expect(empty.server_url).toBe('https://ntfy.sh');
    expect(empty.title).toBe('BigBrother');
    expect(empty.priority).toBe('3');
    expect(empty.auth_mode).toBe('none');
    expect(isCreateNotificationDraftDirty(empty)).toBe(false);

    empty.topic = 'ops';
    expect(isCreateNotificationDraftDirty(empty)).toBe(true);

    expect(parseNtfyTagsInput(' movie， done , , bell ')).toEqual(['movie', 'done', 'bell']);

    const draft = notificationDraftFromView(tokenView);
    expect(draft.auth_mode).toBe('token');
    expect(draft.tags_input).toBe('movie, done');
    expect(isNotificationDraftDirty(tokenView, draft)).toBe(false);

    // Switch token -> basic Auth clears token and preserves password whitespace
    draft.auth_mode = 'basic';
    draft.username = ' alice ';
    draft.password = setSecretInput(draft.password, ' pw with space ');
    draft.tags_input = 'film，alert';
    expect(isNotificationDraftDirty(tokenView, draft)).toBe(true);
    expect(validateNotificationDraftClient(draft).fieldErrors).toEqual({});
    expect(buildNotificationPatchFromDraft(draft, false)).toEqual({
      name: 'ntfy 通知',
      provider: 'ntfy',
      enabled: true,
      server_url: 'https://ntfy.example.com/ntfy',
      topic: 'media-alerts',
      token: { action: 'clear' },
      username: 'alice',
      password: { action: 'set', value: ' pw with space ' },
      title: 'BigBrother',
      priority: 4,
      tags: ['film', 'alert'],
    });

    // Switch basic -> none clears both token and password
    draft.auth_mode = 'none';
    expect(buildNotificationPatchFromDraft(draft, false)).toMatchObject({
      token: { action: 'clear' },
      username: '',
      password: { action: 'clear' },
    });

    // Switching back to original auth mode ignores hidden draft values from inactive modes
    const reverted = notificationDraftFromView(tokenView);
    reverted.auth_mode = 'basic';
    reverted.username = 'bob';
    reverted.password = setSecretInput(reverted.password, 'temp-pw');
    expect(isNotificationDraftDirty(tokenView, reverted)).toBe(true);
    reverted.auth_mode = 'token';
    expect(isNotificationDraftDirty(tokenView, reverted)).toBe(false);

    const createToggle = createEmptyNotificationDraft('ntfy', []);
    createToggle.auth_mode = 'token';
    createToggle.token = setSecretInput(createToggle.token, 'temp-token');
    expect(isCreateNotificationDraftDirty(createToggle)).toBe(true);
    createToggle.auth_mode = 'none';
    expect(isCreateNotificationDraftDirty(createToggle)).toBe(false);

    const providerSwitch = createEmptyNotificationDraft('telegram', []);
    expect(isCreateNotificationDraftDirty(providerSwitch)).toBe(false);
    providerSwitch.provider = 'ntfy';
    expect(isCreateNotificationDraftDirty(providerSwitch)).toBe(true);
    providerSwitch.provider = 'telegram';
    expect(isCreateNotificationDraftDirty(providerSwitch)).toBe(false);
  });

  test('validates topic, priority, and active auth mode credentials on client', () => {
    const draft = createEmptyNotificationDraft('ntfy', []);
    expect(validateNotificationDraftClient(draft).fieldErrors.topic).toBeTruthy();

    draft.topic = 'bad/topic';
    draft.priority = '6';
    draft.auth_mode = 'token';
    const errs = validateNotificationDraftClient(draft).fieldErrors;
    expect(errs.topic).toBeTruthy();
    expect(errs.priority).toBeTruthy();
    expect(errs.token).toBeTruthy();

    draft.topic = 'ok-topic';
    draft.priority = '2';
    draft.auth_mode = 'basic';
    const basicErrs = validateNotificationDraftClient(draft).fieldErrors;
    expect(basicErrs.username).toBeTruthy();
    expect(basicErrs.password).toBeTruthy();
  });

  test('shares parseIntegerValue and validates telegram chat_id cleanly', () => {
    expect(parseIntegerValue(' 42 ', '数值')).toEqual({ value: 42 });
    expect(parseIntegerValue('-100999', '数值')).toEqual({ value: -100999 });
    expect(parseIntegerValue('1.5', '数值')).toEqual({ error: '数值必须是整数' });
    expect(parseIntegerValue('9007199254740993', '数值')).toEqual({
      error: '数值数值超出安全整数范围',
    });

    const tg = createEmptyNotificationDraft('telegram', []);
    tg.chat_id = '-100123456';
    expect(validateNotificationDraftClient(tg)).toEqual({
      fieldErrors: {},
      parsedChatId: -100123456,
    });
    tg.chat_id = '0';
    expect(validateNotificationDraftClient(tg)).toEqual({
      fieldErrors: {},
      parsedChatId: 0,
    });
    tg.chat_id = '12.3';
    expect(validateNotificationDraftClient(tg).fieldErrors.chat_id).toBe('Chat ID必须是整数');
    tg.chat_id = '9007199254740993';
    expect(validateNotificationDraftClient(tg).fieldErrors.chat_id).toBe(
      'Chat ID数值超出安全整数范围',
    );
  });
});

describe('emby webhook draft helpers and callback URL preview', () => {
  test('tracks webhook enable and secret token dirtiness under media.emby', () => {
    const config = makeConfigResponse();
    const drafts = buildAllDrafts(config);
    expect(computeDirtySections(config, drafts)['media.emby']).toBe(false);

    drafts.media_emby.webhook_enable = true;
    expect(computeDirtySections(config, drafts)['media.emby']).toBe(true);

    drafts.media_emby.webhook_enable = false;
    drafts.media_emby.webhook_token = setSecretInput(drafts.media_emby.webhook_token, 'new-tok');
    expect(computeDirtySections(config, drafts)['media.emby']).toBe(true);
  });

  test('generates url-safe token and builds callback previews for all four modes', () => {
    const token = generateWebhookToken();
    expect(token.length).toBeGreaterThanOrEqual(24);
    expect(token).toMatch(/^[A-Za-z0-9_-]+$/);

    const open = buildEmbyWebhookCallbackUrl(
      'http://nas.local:3200/',
      createSecretFieldState({ configured: false, preview: null }),
    );
    expect(open.mode).toBe('open');
    expect(open.url).toBe('http://nas.local:3200/api/webhooks/emby');

    const configured = buildEmbyWebhookCallbackUrl(
      'http://nas.local:3200',
      createSecretFieldState({ configured: true, preview: 'ab...yz' }),
    );
    expect(configured.mode).toBe('configured');
    expect(configured.url).toBe('http://nas.local:3200/api/webhooks/emby?token=<YOUR_TOKEN>');

    const draft = buildEmbyWebhookCallbackUrl(
      'http://nas.local:3200',
      setSecretInput(createSecretFieldState({ configured: true, preview: 'ab...yz' }), 'tok+1/2='),
    );
    expect(draft.mode).toBe('draft');
    expect(draft.url).toBe('http://nas.local:3200/api/webhooks/emby?token=tok%2B1%2F2%3D');

    const clearing = buildEmbyWebhookCallbackUrl(
      'null',
      markSecretClear(createSecretFieldState({ configured: true, preview: 'ab...yz' })),
      { host: '0.0.0.0', port: 3201 },
    );
    expect(clearing.mode).toBe('pending_clear');
    expect(clearing.url).toBe('http://127.0.0.1:3201/api/webhooks/emby');
  });
});
