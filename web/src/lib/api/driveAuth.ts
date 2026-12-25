import { fetchJson, jsonInit, postJsonEmpty, requestJson } from './client';

// ── Drive Auth (per-drive) ──

export type DriveAuthorizationState =
  | 'unconfigured'
  | 'unauthorized'
  | 'authorized'
  | 'expired';

export type DriveAuthActionKind = 'test' | 'reauthorize';

export interface DriveAuthLastCheck {
  action: DriveAuthActionKind;
  ok: boolean;
  checked_at: string;
  message: string;
  error: string | null;
  root_entry_count: number | null;
}

export interface DriveAuthStatus {
  credentials_configured: boolean;
  status: DriveAuthorizationState;
  expires_at: string | null;
  has_refresh_token: boolean;
  has_cookie: boolean;
  last_check: DriveAuthLastCheck | null;
}

export type DriveQrAuthMode = 'hybrid' | 'openapi_only';

export interface DriveQrSessionStart {
  session_id: string;
  mode: DriveQrAuthMode;
  qrcode_url: string;
  qrcode_svg: string;
  qrcode_image?: string;
  expires_in: number;
}

export type DriveQrPollResult =
  | { status: 'waiting'; drive_auth?: DriveAuthStatus | null }
  | { status: 'scanned'; drive_auth?: DriveAuthStatus | null }
  | {
      status: 'confirmed';
      mode: DriveQrAuthMode;
      has_cookie: boolean;
      drive_auth?: DriveAuthStatus | null;
    }
  | {
      status: 'fallback_pkce';
      mode: 'openapi_only';
      qrcode_url: string;
      qrcode_svg: string;
      error?: string | null;
      drive_auth?: DriveAuthStatus | null;
    }
  | { status: 'expired'; drive_auth?: DriveAuthStatus | null }
  | { status: 'canceled'; drive_auth?: DriveAuthStatus | null };

export type Pan123AuthStatus = DriveAuthStatus;

export async function getDriveAuthStatus(driveId: string): Promise<DriveAuthStatus> {
  return fetchJson<DriveAuthStatus>(`/api/drives/${encodeURIComponent(driveId)}/auth`);
}

export async function testDriveAuth(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(`/api/drives/${encodeURIComponent(driveId)}/auth/test`);
}

export async function reauthorizeDriveAuth(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/reauthorize`,
  );
}

export async function clearDriveAuthCache(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/cache/clear`,
  );
}

export async function startDriveQrAuth(
  driveId: string,
  openapiOnly = false,
): Promise<DriveQrSessionStart> {
  return requestJson<DriveQrSessionStart>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/qrcode`,
    jsonInit('POST', { openapi_only: openapiOnly }),
  );
}

export async function pollDriveQrAuth(
  driveId: string,
  sessionId: string,
): Promise<DriveQrPollResult> {
  return fetchJson<DriveQrPollResult>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/qrcode/${encodeURIComponent(sessionId)}`,
  );
}
