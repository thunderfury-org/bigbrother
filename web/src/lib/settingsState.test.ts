import { describe, expect, test } from 'vitest';
import { ApiError, type ConfigResponse } from './api';
import {
  buildAllDrafts,
  cancelSecretClear,
  computeDirtySections,
  computeGroupIndicator,
  computeReadinessItems,
  driveAuthActionLabel,
  driveAuthBanner,
  driveAuthNeedsAttention,
  driveAuthStatusMeta,
  formatDriveTimestamp,
  formatIntegrationCheckDetails,
  hasAnyDirtySection,
  integrationDisplayName,
  isHotReloadSection,
  isIntegrationTestableSection,
  isSecretFieldDirty,
  markSecretClear,
  parseConfigApiError,
  parseDriveAuthApiError,
  parseIntegrationCheckError,
  parseSettingsGroupParam,
  pendingRestartLabel,
  saveSectionToast,
  secretPlaceholder,
  secretStatusBadgeParts,
  secretStatusSummary,
  sectionGroupId,
  sectionReloadBadge,
  sectionTabId,
  selectPrimaryPan123Drive,
  setSecretInput,
  toSecretUpdate,
  createSecretFieldState,
  type ConfigSectionName,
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
          priority: 100,
          remote_path: '/Media',
          username: '13800000000',
          password: { configured: true, preview: null },
          auth_server_base_url: 'https://api.oplist.org',
        },
      ],
      pan115: { request_interval_ms: 1500 },
      pan1: { base_url: 'https://123panfx.com', cookie: unconfigured, reply_message: '' },
      tmdb: { api_key: { configured: true, preview: 'tmdb...9999' } },
      openai: { api_key: unconfigured, base_url: '', model: '' },
      telegram: { bot_token: unconfigured, user_id: 0, api_url: null },
      library: { local_path: '/data/strm' },
      emby: {
        enable: false,
        server_url: null,
        api_key: unconfigured,
        path_mapping: { local_prefix: '', emby_prefix: '' },
      },
      media_server: {
        host: '127.0.0.1',
        port: 3100,
        advertise_base_url: null,
        effective_advertise_base_url: 'http://127.0.0.1:3100',
        strm_path_prefix: '/d',
      },
      emby_proxy: {
        enable: false,
        host: '127.0.0.1',
        port: 8097,
        upstream_base_url: null,
        api_key: unconfigured,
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
    expect(secretStatusSummary(state)).toBe('已配置 sk-1...abcd');
    expect(secretStatusBadgeParts(state)).toEqual({
      tone: 'configured',
      label: '已配置',
      preview: 'sk-1...abcd',
    });
  });

  test('password kind never shows preview and preserves whitespace when untrimmed', () => {
    const state = createSecretFieldState({ configured: true, preview: null });
    expect(secretPlaceholder(state, 'password')).toBe('已配置密码，留空保持不变');
    expect(secretStatusSummary(state, 'password')).toBe('已配置');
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
    expect(secretStatusSummary(cleared)).toBe('待清除');

    const cancelled = cancelSecretClear(cleared);
    expect(isSecretFieldDirty(cancelled)).toBe(false);
    expect(toSecretUpdate(cancelled)).toEqual({ action: 'keep' });

    const typedAfterClear = setSecretInput(cleared, 'new-secret-value');
    expect(typedAfterClear.pendingClear).toBe(false);
    expect(isSecretFieldDirty(typedAfterClear)).toBe(true);
    expect(toSecretUpdate(typedAfterClear)).toEqual({ action: 'set', value: 'new-secret-value' });
    expect(secretPlaceholder(typedAfterClear)).toBe('已输入新值');
    expect(secretStatusSummary(typedAfterClear)).toBe('待更新');
  });

  test('unconfigured state uses natural placeholder and empty badge', () => {
    const empty = createSecretFieldState({ configured: false, preview: null });
    expect(secretPlaceholder(empty)).toBe('输入新值，留空保持不变');
    expect(secretStatusSummary(empty)).toBe('未配置');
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
  test('maps restart sections and 4 groups consistently', () => {
    expect(pendingRestartLabel('media_server')).toBe('Media Server');
    expect(pendingRestartLabel('emby_proxy')).toBe('Emby 播放代理');
    expect(pendingRestartLabel('console')).toBe('Web 控制台');

    expect(sectionGroupId('drives')).toBe('drives');
    expect(sectionGroupId('pan1')).toBe('drives');
    expect(sectionGroupId('pan115')).toBe('drives');
    expect(sectionGroupId('library')).toBe('library');
    expect(sectionGroupId('tmdb')).toBe('library');
    expect(sectionGroupId('openai')).toBe('library');
    expect(sectionGroupId('telegram')).toBe('messaging');
    expect(sectionGroupId('media_server')).toBe('playback');
    expect(sectionGroupId('emby')).toBe('playback');
    expect(sectionGroupId('emby_proxy')).toBe('playback');
    expect(sectionGroupId('console')).toBe('playback');
    expect(sectionTabId('emby')).toBe('playback');
    expect(sectionGroupId('unknown')).toBeNull();
  });

  test('parseSettingsGroupParam accepts valid ids and defaults invalid values to drives', () => {
    expect(parseSettingsGroupParam('drives')).toBe('drives');
    expect(parseSettingsGroupParam('library')).toBe('library');
    expect(parseSettingsGroupParam('messaging')).toBe('messaging');
    expect(parseSettingsGroupParam('playback')).toBe('playback');
    expect(parseSettingsGroupParam(null)).toBe('drives');
    expect(parseSettingsGroupParam(undefined)).toBe('drives');
    expect(parseSettingsGroupParam('')).toBe('drives');
    expect(parseSettingsGroupParam('unknown')).toBe('drives');
  });

  test('classifies live-reload, restart-required, and readonly config sections', () => {
    const hotSections: ConfigSectionName[] = [
      'drives',
      'pan115',
      'pan1',
      'tmdb',
      'openai',
      'telegram',
      'emby',
      'library',
    ];
    for (const sec of hotSections) {
      expect(isHotReloadSection(sec)).toBe(true);
      expect(sectionReloadBadge(sec, [])).toEqual({
        kind: 'live',
        label: '即时生效',
      });
      expect(sectionReloadBadge(sec, ['media_server'])).toEqual({
        kind: 'live',
        label: '即时生效',
      });
    }

    const restartSections: ConfigSectionName[] = ['media_server', 'emby_proxy'];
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

  test('computes save toast semantics across hot-reload, pending-restart, and reverted sections', () => {
    expect(saveSectionToast('drives', '123 云盘', [])).toEqual({
      kind: 'success',
      message: '已保存「123 云盘」配置，已立即生效',
    });
    expect(saveSectionToast('media_server', 'Media Server', ['media_server'])).toEqual({
      kind: 'warning',
      message: '已保存「Media Server」配置，需重启 BigBrother 服务后生效',
    });
    expect(saveSectionToast('media_server', 'Media Server', [])).toEqual({
      kind: 'success',
      message: '已保存「Media Server」配置',
    });
  });

  test('selectPrimaryPan123Drive prefers highest-priority enabled pan123 drive', () => {
    const picked = selectPrimaryPan123Drive([
      {
        id: 'pan115-main',
        name: '115',
        provider: 'pan115',
        enabled: true,
        priority: 999,
        remote_path: '/115',
        auth_server_base_url: 'https://api.oplist.org',
        client_id: '',
        refresh_token: { configured: false, preview: null },
      },
      {
        id: 'pan123-disabled',
        name: 'disabled',
        provider: 'pan123',
        enabled: false,
        priority: 500,
        remote_path: '/d',
        username: 'd',
        password: { configured: false, preview: null },
        auth_server_base_url: 'https://api.oplist.org',
      },
      {
        id: 'pan123-low',
        name: 'low',
        provider: 'pan123',
        enabled: true,
        priority: 10,
        remote_path: '/low',
        username: 'low',
        password: { configured: false, preview: null },
        auth_server_base_url: 'https://api.oplist.org',
      },
      {
        id: 'pan123-high',
        name: 'high',
        provider: 'pan123',
        enabled: true,
        priority: 100,
        remote_path: '/high',
        username: 'high',
        password: { configured: false, preview: null },
        auth_server_base_url: 'https://api.oplist.org',
      },
    ]);
    expect(picked?.id).toBe('pan123-high');
  });
});

describe('dirty section detection', () => {
  test('detects edits, whitespace normalization, secrets, booleans, and reverts cleanly', () => {
    const config = makeConfigResponse();
    const drafts = buildAllDrafts(config);

    expect(hasAnyDirtySection(computeDirtySections(config, drafts))).toBe(false);
    expect(hasAnyDirtySection(computeDirtySections(null, drafts))).toBe(false);

    // Optional URL field whitespace-only stays clean because server value is null -> ''
    drafts.media_server.advertise_base_url = '   ';
    expect(computeDirtySections(config, drafts).media_server).toBe(false);

    // Port numeric string with surrounding spaces matches server port
    drafts.media_server.port = ' 3100 ';
    expect(computeDirtySections(config, drafts).media_server).toBe(false);

    // Numeric input coercion (Svelte <input type="number"> assigns number at runtime)
    (drafts.pan115 as { request_interval_ms: string | number }).request_interval_ms = 1500;
    expect(computeDirtySections(config, drafts).pan115).toBe(false);
    (drafts.pan115 as { request_interval_ms: string | number }).request_interval_ms = 2500;
    expect(computeDirtySections(config, drafts).pan115).toBe(true);
    drafts.pan115.request_interval_ms = '1500';

    // Real modification marks section dirty
    drafts.media_server.port = '3201';
    drafts.emby.enable = true;
    drafts.tmdb.api_key = setSecretInput(drafts.tmdb.api_key, 'new-key');
    let dirty = computeDirtySections(config, drafts);
    expect(dirty.media_server).toBe(true);
    expect(dirty.emby).toBe(true);
    expect(dirty.tmdb).toBe(true);
    expect(dirty.drives).toBe(false);
    expect(hasAnyDirtySection(dirty)).toBe(true);

    // Reverting back to server values clears dirty flag
    drafts.media_server.port = '3100';
    drafts.emby.enable = false;
    drafts.tmdb.api_key = setSecretInput(drafts.tmdb.api_key, '');
    dirty = computeDirtySections(config, drafts);
    expect(hasAnyDirtySection(dirty)).toBe(false);

    // Password preserves untrimmed spaces
    drafts.drives.password = setSecretInput(drafts.drives.password, '   ');
    expect(computeDirtySections(config, drafts).drives).toBe(true);
  });
});

describe('readiness bar and sidebar indicators', () => {
  test('computes core required and optional readiness items accurately', () => {
    const config = makeConfigResponse();
    const items = computeReadinessItems(config, {
      credentials_configured: true,
      status: 'authorized',
      expires_at: '2027-01-01T00:00:00Z',
      has_refresh_token: true,
      last_check: null,
    });
    expect(items).toEqual([
      {
        id: 'pan123',
        label: '123 云盘',
        statusLabel: '已授权',
        tone: 'ok',
        required: true,
        group: 'drives',
        anchorId: 'section-drives',
      },
      {
        id: 'library',
        label: '媒体库路径',
        statusLabel: '已配置',
        tone: 'ok',
        required: true,
        group: 'library',
        anchorId: 'section-library',
      },
      {
        id: 'tmdb',
        label: 'TMDB',
        statusLabel: '已配置',
        tone: 'ok',
        required: true,
        group: 'library',
        anchorId: 'section-tmdb',
      },
      {
        id: 'telegram',
        label: 'Telegram',
        statusLabel: '未启用',
        tone: 'optional',
        required: false,
        group: 'messaging',
        anchorId: 'section-telegram',
      },
    ]);

    const incompleteConfig = makeConfigResponse();
    incompleteConfig.sections.library.local_path = '  ';
    incompleteConfig.sections.tmdb.api_key = { configured: false, preview: null };
    incompleteConfig.sections.telegram.bot_token = { configured: true, preview: '1234...tok' };
    const incompleteItems = computeReadinessItems(incompleteConfig, {
      credentials_configured: true,
      status: 'expired',
      expires_at: '2025-01-01T00:00:00Z',
      has_refresh_token: false,
      last_check: null,
    });
    expect(incompleteItems.map((i) => [i.id, i.tone, i.statusLabel])).toEqual([
      ['pan123', 'danger', '已过期'],
      ['library', 'muted', '待配置'],
      ['tmdb', 'muted', '待配置'],
      ['telegram', 'ok', '已配置'],
    ]);
  });

  test('orders group indicator priority as danger > dirty > warn > null', () => {
    const config = makeConfigResponse({ pending_restart_sections: ['media_server'] });
    const drafts = buildAllDrafts(config);
    const cleanDirty = computeDirtySections(config, drafts);

    // Pending restart in playback -> warn; healthy drives -> null
    expect(computeGroupIndicator('playback', config, null, cleanDirty)).toEqual({
      tone: 'warn',
      title: '存在待重启生效的变更',
    });
    expect(computeGroupIndicator('drives', config, null, cleanDirty)).toBeNull();

    // Unauthorized drive -> warn
    expect(
      computeGroupIndicator(
        'drives',
        config,
        {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          last_check: null,
        },
        cleanDirty,
      ),
    ).toEqual({ tone: 'warn', title: '123 云盘尚未授权' });

    // Dirty overrides unauthorized warn
    drafts.pan1.reply_message = 'edited';
    const withDirtyDrives = computeDirtySections(config, drafts);
    expect(
      computeGroupIndicator(
        'drives',
        config,
        {
          credentials_configured: true,
          status: 'unauthorized',
          expires_at: null,
          has_refresh_token: false,
          last_check: null,
        },
        withDirtyDrives,
      ),
    ).toEqual({ tone: 'dirty', title: '存在未保存更改' });

    // Expired drive overrides dirty
    expect(
      computeGroupIndicator(
        'drives',
        config,
        {
          credentials_configured: true,
          status: 'expired',
          expires_at: '2025-01-01T00:00:00Z',
          has_refresh_token: false,
          last_check: null,
        },
        withDirtyDrives,
      ),
    ).toEqual({ tone: 'danger', title: '123 云盘令牌已过期' });
  });
});

describe('pan123 drive auth state helpers', () => {
  test('maps status labels, action labels, and top attention banners', () => {
    expect(driveAuthStatusMeta('unconfigured')).toEqual({ label: '未配置', tone: 'muted' });
    expect(driveAuthStatusMeta('unauthorized')).toEqual({ label: '未授权', tone: 'warn' });
    expect(driveAuthStatusMeta('authorized')).toEqual({ label: '已授权', tone: 'ok' });
    expect(driveAuthStatusMeta('expired')).toEqual({ label: '已过期', tone: 'danger' });

    expect(driveAuthActionLabel('test')).toBe('测试连接');
    expect(driveAuthActionLabel('reauthorize')).toBe('重新授权');

    expect(driveAuthNeedsAttention(null)).toBe(false);
    expect(
      driveAuthNeedsAttention({
        credentials_configured: false,
        status: 'unconfigured',
        expires_at: null,
        has_refresh_token: false,
        last_check: null,
      }),
    ).toBe(false);
    expect(
      driveAuthBanner({
        credentials_configured: false,
        status: 'unconfigured',
        expires_at: null,
        has_refresh_token: false,
        last_check: null,
      }),
    ).toBeNull();
    expect(
      driveAuthBanner({
        credentials_configured: true,
        status: 'authorized',
        expires_at: null,
        has_refresh_token: true,
        last_check: null,
      }),
    ).toBeNull();

    const unauthorized = {
      credentials_configured: true,
      status: 'unauthorized' as const,
      expires_at: null,
      has_refresh_token: false,
      last_check: null,
    };
    expect(driveAuthNeedsAttention(unauthorized)).toBe(true);
    expect(driveAuthBanner(unauthorized)).toMatchObject({
      tone: 'warn',
      title: '123 云盘尚未完成授权',
    });

    const expired = {
      credentials_configured: true,
      status: 'expired' as const,
      expires_at: '2025-01-01T00:00:00Z',
      has_refresh_token: false,
      last_check: null,
    };
    expect(driveAuthNeedsAttention(expired)).toBe(true);
    expect(driveAuthBanner(expired)).toMatchObject({
      tone: 'danger',
      title: '123 云盘访问令牌已过期',
    });
    expect(formatDriveTimestamp(null)).toBe('—');
  });

  test('parseDriveAuthApiError extracts message and updated drive_auth snapshot', () => {
    const snapshot = {
      credentials_configured: true,
      status: 'unauthorized' as const,
      expires_at: null,
      has_refresh_token: false,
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
    });
    expect(parseDriveAuthApiError(new ApiError(503, 'unavailable'))).toEqual({
      message: 'unavailable',
      driveAuth: null,
    });
  });
});

describe('integration connectivity state helpers', () => {
  test('isIntegrationTestableSection and integrationDisplayName identify the 5 targets', () => {
    expect(isIntegrationTestableSection('pan1')).toBe(true);
    expect(isIntegrationTestableSection('tmdb')).toBe(true);
    expect(isIntegrationTestableSection('openai')).toBe(true);
    expect(isIntegrationTestableSection('emby')).toBe(true);
    expect(isIntegrationTestableSection('telegram')).toBe(true);
    expect(isIntegrationTestableSection('drives')).toBe(false);
    expect(isIntegrationTestableSection('console')).toBe(false);

    expect(integrationDisplayName('pan1')).toBe('123 分享社区');
    expect(integrationDisplayName('tmdb')).toBe('TMDB');
    expect(integrationDisplayName('openai')).toBe('OpenAI');
    expect(integrationDisplayName('emby')).toBe('Emby 通知');
    expect(integrationDisplayName('telegram')).toBe('Telegram 机器人');
  });

  test('parseIntegrationCheckError extracts structured check result and plain fallbacks', () => {
    const structured = {
      target: 'telegram' as const,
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

  test('formatIntegrationCheckDetails renders detail chips for pan1, openai, emby, and telegram', () => {
    expect(formatIntegrationCheckDetails(null)).toEqual([]);
    expect(formatIntegrationCheckDetails({ kind: 'pan1', uid: 25729 })).toEqual(['UID: 25729']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'openai',
        model: 'gpt-4o-mini',
        listed_models_count: 12,
        model_listed: true,
      }),
    ).toEqual(['模型: gpt-4o-mini', '可用列表: 12 个', '模型在列']);
    expect(
      formatIntegrationCheckDetails({
        kind: 'openai',
        model: 'custom-llm',
        listed_models_count: 2,
        model_listed: false,
      }),
    ).toEqual(['模型: custom-llm', '可用列表: 2 个', '模型未在列表出现']);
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
  });
});
