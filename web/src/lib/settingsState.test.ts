import { describe, expect, test } from 'vitest';
import { ApiError } from './api';
import {
  cancelSecretClear,
  createSecretFieldState,
  driveAuthActionLabel,
  driveAuthBanner,
  driveAuthNeedsAttention,
  driveAuthStatusMeta,
  formatDriveTimestamp,
  formatIntegrationCheckDetails,
  integrationDisplayName,
  isHotReloadSection,
  isIntegrationTestableSection,
  markSecretClear,
  parseConfigApiError,
  parseDriveAuthApiError,
  parseIntegrationCheckError,
  pendingRestartLabel,
  saveSectionToast,
  secretPlaceholder,
  secretStatusSummary,
  sectionReloadBadge,
  sectionTabId,
  setSecretInput,
  toSecretUpdate,
  type ConfigSectionName,
} from './settingsState';

describe('secret field tri-state helpers', () => {
  test('starts in keep mode without plaintext input', () => {
    const state = createSecretFieldState({ configured: true, preview: 'sk-1...abcd' });
    expect(toSecretUpdate(state)).toEqual({ action: 'keep' });
    expect(secretPlaceholder(state)).toBe('已配置，留空保持不变');
    expect(secretStatusSummary(state)).toBe('已配置 (sk-1...abcd)');
  });

  test('password kind never shows preview and preserves whitespace when untrimmed', () => {
    const state = createSecretFieldState({ configured: true, preview: null });
    expect(secretPlaceholder(state, 'password')).toBe('已配置密码，留空保持不变');
    expect(secretStatusSummary(state, 'password')).toBe('已配置（密码不回显）');

    const withSpaces = setSecretInput(state, '  pass  ');
    expect(toSecretUpdate(withSpaces, false)).toEqual({ action: 'set', value: '  pass  ' });
    expect(toSecretUpdate(setSecretInput(state, '   '), true)).toEqual({ action: 'keep' });
  });

  test('markSecretClear -> cancelSecretClear -> typing new value transitions cleanly', () => {
    const initial = createSecretFieldState({ configured: true, preview: 'abc...xyz' });
    const cleared = markSecretClear(initial);
    expect(toSecretUpdate(cleared)).toEqual({ action: 'clear' });
    expect(secretPlaceholder(cleared)).toBe('保存后将清空当前配置值');
    expect(secretStatusSummary(cleared)).toBe('待清除（保存后生效）');

    const cancelled = cancelSecretClear(cleared);
    expect(toSecretUpdate(cancelled)).toEqual({ action: 'keep' });

    const typedAfterClear = setSecretInput(cleared, 'new-secret-value');
    expect(typedAfterClear.pendingClear).toBe(false);
    expect(toSecretUpdate(typedAfterClear)).toEqual({ action: 'set', value: 'new-secret-value' });
    expect(secretStatusSummary(typedAfterClear)).toBe('待更新（保存后生效）');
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

describe('section labels and tabs', () => {
  test('maps restart sections and tabs consistently', () => {
    expect(pendingRestartLabel('media_server')).toBe('Media Server (本地 STRM 服务)');
    expect(pendingRestartLabel('emby_proxy')).toBe('Emby Proxy');
    expect(pendingRestartLabel('console')).toBe('Web 控制台');
    expect(sectionTabId('pan123')).toBe('drives');
    expect(sectionTabId('media_server')).toBe('media');
    expect(sectionTabId('telegram')).toBe('metadata');
    expect(sectionTabId('emby_proxy')).toBe('services');
    expect(sectionTabId('unknown')).toBeNull();
  });

  test('classifies live-reload, restart-required, and readonly config sections', () => {
    const hotSections: ConfigSectionName[] = [
      'pan123',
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
        label: '保存后立即生效',
      });
      expect(sectionReloadBadge(sec, ['media_server'])).toEqual({
        kind: 'live',
        label: '保存后立即生效',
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
        label: '需重启生效（已变更）',
      });
    }

    expect(isHotReloadSection('console')).toBe(false);
    expect(sectionReloadBadge('console', [])).toEqual({
      kind: 'readonly',
      label: '只读 · 需重启生效',
    });
  });

  test('computes save toast semantics across hot-reload, pending-restart, and reverted sections', () => {
    expect(saveSectionToast('pan123', '123 云盘', [])).toEqual({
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
    expect(saveSectionToast('telegram', 'Telegram 机器人', [])).toEqual({
      kind: 'success',
      message: '已保存「Telegram 机器人」配置，已立即生效',
    });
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
      driveAuthNeedsAttention({
        credentials_configured: true,
        status: 'authorized',
        expires_at: null,
        has_refresh_token: true,
        last_check: null,
      }),
    ).toBe(false);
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
      title: '123 云盘（Library Drive）尚未完成授权',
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
      title: '123 云盘（Library Drive）访问令牌已过期',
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
    expect(isIntegrationTestableSection('pan123')).toBe(false);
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
