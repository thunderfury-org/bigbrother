import type { SecretStatus, SecretUpdate } from '../api';

export type SecretKind = 'password' | 'secret';

export interface SecretFieldState {
  status: SecretStatus;
  input: string;
  pendingClear: boolean;
}

export const UNCONFIGURED_SECRET: SecretStatus = { configured: false, preview: null };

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

export function isSecretFieldDirty(state: SecretFieldState, trimValue = true): boolean {
  if (state.pendingClear) return true;
  return trimValue ? state.input.trim().length > 0 : state.input.length > 0;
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
    return '保存后将清空当前值';
  }
  if (state.input.length > 0) {
    return '已输入新值';
  }
  if (state.status.configured) {
    return kind === 'password' ? '已配置密码，留空保持不变' : '已配置，留空保持不变';
  }
  return '输入新值，留空保持不变';
}

export interface SecretStatusBadgeParts {
  tone: 'clear' | 'pending' | 'configured' | 'empty';
  label: string;
  preview: string | null;
}

export function secretStatusBadgeParts(
  state: SecretFieldState,
  kind: SecretKind = 'secret',
): SecretStatusBadgeParts {
  if (state.pendingClear) {
    return { tone: 'clear', label: '待清除', preview: null };
  }
  if (state.input.length > 0) {
    return { tone: 'pending', label: '待更新', preview: null };
  }
  if (state.status.configured) {
    return {
      tone: 'configured',
      label: '已配置',
      preview: kind === 'password' ? null : state.status.preview,
    };
  }
  return { tone: 'empty', label: '未配置', preview: null };
}
