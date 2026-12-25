import {
  ApiError,
  type IntegrationCheckResult,
  type IntegrationProbeDetails,
  type IntegrationTestTarget,
} from '../api';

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

export function formatDriveTimestamp(iso: string | null): string {
  if (!iso) return '—';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString('zh-CN', { hour12: false });
}

export interface ParsedIntegrationCheckError {
  message: string;
  result: IntegrationCheckResult | null;
}

export function parseIntegrationCheckError(err: unknown): ParsedIntegrationCheckError {
  if (!(err instanceof ApiError)) {
    return {
      message: err instanceof Error ? err.message : String(err),
      result: null,
    };
  }

  try {
    const parsed = JSON.parse(err.body) as {
      target?: unknown;
      ok?: unknown;
      checked_at?: unknown;
      message?: unknown;
      details?: unknown;
      error?: unknown;
    };
    if (
      typeof parsed.target === 'string' &&
      typeof parsed.ok === 'boolean' &&
      typeof parsed.checked_at === 'string' &&
      typeof parsed.message === 'string'
    ) {
      const result: IntegrationCheckResult = {
        target: parsed.target as IntegrationTestTarget,
        ok: parsed.ok,
        checked_at: parsed.checked_at,
        message: parsed.message,
        details:
          parsed.details && typeof parsed.details === 'object'
            ? (parsed.details as IntegrationCheckResult['details'])
            : null,
        error: typeof parsed.error === 'string' ? parsed.error : null,
      };
      const message = result.error?.trim() ? result.error : result.message;
      return { message, result };
    }

    const message =
      typeof parsed.error === 'string' && parsed.error.trim().length > 0
        ? parsed.error
        : err.body || `HTTP ${err.status}`;
    return { message, result: null };
  } catch {
    return {
      message: err.body || `HTTP ${err.status}`,
      result: null,
    };
  }
}

export function formatIntegrationCheckDetails(
  details: IntegrationProbeDetails | null | undefined,
): string[] {
  if (!details) return [];
  switch (details.kind) {
    case 'pan1':
      return [`UID: ${details.uid}`];
    case 'llm': {
      const chips = [`模型: ${details.model}`];
      if (details.listed_models_count !== undefined) {
        chips.push(`可用列表: ${details.listed_models_count} 个`);
      }
      if (details.model_listed === true) {
        chips.push('模型在列');
      } else if (details.model_listed === false) {
        chips.push('模型未在列表出现');
      }
      return chips;
    }
    case 'emby': {
      const chips: string[] = [];
      if (details.server_name) chips.push(`服务: ${details.server_name}`);
      if (details.version) chips.push(`版本: ${details.version}`);
      if (details.server_id) chips.push(`ID: ${details.server_id}`);
      chips.push(details.notify_enabled ? '增量通知: 已启用' : '增量通知: 未启用');
      return chips;
    }
    case 'telegram': {
      const chips: string[] = [];
      if (details.username) chips.push(`@${details.username}`);
      if (details.first_name) chips.push(details.first_name);
      chips.push(`Bot ID: ${details.bot_id}`);
      return chips;
    }
    case 'ntfy': {
      const chips = [`主题: ${details.topic}`, `服务: ${details.server_url}`];
      if (details.message_id) chips.push(`消息 ID: ${details.message_id}`);
      return chips;
    }
  }
}
