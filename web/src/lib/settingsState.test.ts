import { describe, expect, test } from 'vitest';
import { ApiError } from './api';
import {
  cancelSecretClear,
  createSecretFieldState,
  markSecretClear,
  parseConfigApiError,
  pendingRestartLabel,
  secretPlaceholder,
  secretStatusSummary,
  sectionTabId,
  setSecretInput,
  toSecretUpdate,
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
});
