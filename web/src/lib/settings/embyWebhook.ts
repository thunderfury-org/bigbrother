import type { SecretFieldState } from './secrets';

export interface WebhookCallbackPreview {
  url: string;
  mode: 'draft' | 'configured' | 'open' | 'pending_clear';
  hint: string;
}

const TOKEN_BYTE_LENGTH = 24;
const URL_SAFE_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  if (typeof btoa === 'function') {
    return btoa(binary).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '');
  }
  let out = '';
  for (let i = 0; i < bytes.length; i += 1) {
    out += URL_SAFE_ALPHABET[bytes[i] % URL_SAFE_ALPHABET.length];
  }
  return out;
}

export function generateWebhookToken(): string {
  const bytes = new Uint8Array(TOKEN_BYTE_LENGTH);
  const cryptoObj = globalThis.crypto;
  if (cryptoObj && typeof cryptoObj.getRandomValues === 'function') {
    cryptoObj.getRandomValues(bytes);
    return bytesToBase64Url(bytes);
  }
  let fallback = '';
  for (let i = 0; i < 32; i += 1) {
    const idx = Math.floor(Math.random() * URL_SAFE_ALPHABET.length);
    fallback += URL_SAFE_ALPHABET[idx];
  }
  return fallback;
}

function resolveWebhookOrigin(
  origin: string,
  consoleFallback?: { host: string; port: number },
): string {
  const trimmed = origin.trim();
  if (trimmed && trimmed !== 'null') {
    return trimmed.replace(/\/+$/, '');
  }
  if (consoleFallback) {
    const host = consoleFallback.host === '0.0.0.0' ? '127.0.0.1' : consoleFallback.host;
    return `http://${host}:${consoleFallback.port}`;
  }
  return 'http://127.0.0.1:3200';
}

export function buildEmbyWebhookCallbackUrl(
  origin: string,
  tokenField: SecretFieldState,
  consoleFallback?: { host: string; port: number },
): WebhookCallbackPreview {
  const baseUrl = `${resolveWebhookOrigin(origin, consoleFallback)}/api/webhooks/emby`;
  const draftToken = tokenField.input.trim();

  if (draftToken.length > 0 && !tokenField.pendingClear) {
    return {
      url: `${baseUrl}?token=${encodeURIComponent(draftToken)}`,
      mode: 'draft',
      hint: '当前地址包含尚未保存的新密钥，可先复制后再保存更改；保存后不再回显明文。',
    };
  }

  if (tokenField.pendingClear) {
    return {
      url: baseUrl,
      mode: 'pending_clear',
      hint: '保存后将清除回调密钥并切换为免密接收模式。',
    };
  }

  if (tokenField.status.configured) {
    return {
      url: `${baseUrl}?token=<YOUR_TOKEN>`,
      mode: 'configured',
      hint: '已启用密钥校验。请将 <YOUR_TOKEN> 替换为你的密钥，或点击随机生成后复制完整地址并保存。',
    };
  }

  return {
    url: baseUrl,
    mode: 'open',
    hint: '未设置密钥，当前为免密接收模式；填入 Emby 回调插件并勾选新媒体入库事件即可。',
  };
}
