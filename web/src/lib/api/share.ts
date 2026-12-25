import { jsonInit, requestJson } from './client';
import type { ImportSummary } from './imports';

export interface ShareImportResult {
  url: string;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export async function importShareUrl(url: string, description?: string): Promise<ShareImportResult> {
  const payload: { url: string; description?: string } = { url };
  if (description) payload.description = description;
  return requestJson<ShareImportResult>('/api/shares/import', jsonInit('POST', payload));
}
