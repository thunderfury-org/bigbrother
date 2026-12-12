import { ApiError, type SecretStatus, type SecretUpdate } from './api';

export type SecretKind = 'password' | 'secret';
export type SettingsTabId = 'drives' | 'media' | 'metadata' | 'services';

export interface SecretFieldState {
  status: SecretStatus;
  input: string;
  pendingClear: boolean;
}

export function createSecretFieldState(status: SecretStatus): SecretFieldState {
  return {
    status,
    input: '',
    pendingClear: false,
  };
}

export function setSecretInput(state: SecretFieldState, value: string): SecretFieldState {
  return {
    ...state,
    input: value,
    pendingClear: value.length > 0 ? false : state.pendingClear,
  };
}

export function markSecretClear(state: SecretFieldState): SecretFieldState {
  return {
    ...state,
    input: '',
    pendingClear: true,
  };
}

export function cancelSecretClear(state: SecretFieldState): SecretFieldState {
  return {
    ...state,
    pendingClear: false,
  };
}

export function toSecretUpdate(state: SecretFieldState, trimValue = true): SecretUpdate {
  if (state.pendingClear) {
    return { action: 'clear' };
  }
  const value = trimValue ? state.input.trim() : state.input;
  if (value.length > 0) {
    return { action: 'set', value };
  }
  return { action: 'keep' };
}

export function secretPlaceholder(state: SecretFieldState, kind: SecretKind = 'secret'): string {
  if (state.pendingClear) {
    return '保存后将清空当前配置值';
  }
  if (state.status.configured) {
    return kind === 'password' ? '已配置密码，留空保持不变' : '已配置，留空保持不变';
  }
  return '未配置，输入新值（留空保持不变）';
}

export function secretStatusSummary(state: SecretFieldState, kind: SecretKind = 'secret'): string {
  if (state.pendingClear) {
    return '待清除（保存后生效）';
  }
  if (state.input.length > 0) {
    return '待更新（保存后生效）';
  }
  if (state.status.configured) {
    if (kind === 'password') {
      return '已配置（密码不回显）';
    }
    return state.status.preview ? `已配置 (${state.status.preview})` : '已配置';
  }
  return '未配置';
}

export interface ParsedConfigError {
  summary: string;
  fieldErrors: Record<string, string>;
}

export function parseConfigApiError(err: unknown): ParsedConfigError {
  if (!(err instanceof ApiError)) {
    return {
      summary: err instanceof Error ? err.message : String(err),
      fieldErrors: {},
    };
  }

  try {
    const parsed = JSON.parse(err.body) as {
      error?: unknown;
      errors?: unknown;
    };
    const fieldErrors: Record<string, string> = {};
    if (Array.isArray(parsed.errors)) {
      for (const item of parsed.errors) {
        if (
          item &&
          typeof item === 'object' &&
          'field' in item &&
          'message' in item &&
          typeof item.field === 'string' &&
          typeof item.message === 'string'
        ) {
          fieldErrors[item.field] = fieldErrors[item.field]
            ? `${fieldErrors[item.field]}；${item.message}`
            : item.message;
        }
      }
    }
    const summary =
      typeof parsed.error === 'string' && parsed.error.trim().length > 0
        ? parsed.error
        : err.body || `HTTP ${err.status}`;
    return { summary, fieldErrors };
  } catch {
    return {
      summary: err.body || `HTTP ${err.status}`,
      fieldErrors: {},
    };
  }
}

export function pendingRestartLabel(section: string): string {
  switch (section) {
    case 'media_server':
      return 'Media Server (本地 STRM 服务)';
    case 'emby_proxy':
      return 'Emby Proxy';
    case 'console':
      return 'Web 控制台';
    default:
      return section;
  }
}

export function sectionTabId(section: string): SettingsTabId | null {
  switch (section) {
    case 'pan123':
    case 'pan1':
    case 'pan115':
      return 'drives';
    case 'library':
    case 'media_server':
      return 'media';
    case 'tmdb':
    case 'openai':
    case 'telegram':
    case 'emby':
      return 'metadata';
    case 'emby_proxy':
    case 'console':
      return 'services';
    default:
      return null;
  }
}
