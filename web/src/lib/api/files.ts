import { fetchJson, jsonInit, requestJson } from './client';
import type { ImportSummary } from './imports';

export interface FileSearchPage {
  items: FileSearchItem[];
}

export interface FileSearchItem {
  id: number;
  size: number;
  hash_type: string;
  hash_value: string;
  locations: FileLocation[];
}

export interface FileLocation {
  file_name: string;
  file_path: string;
  descriptions: string[];
}

export async function searchFiles(keyword: string, limit: number): Promise<FileSearchPage> {
  const params = new URLSearchParams();
  if (keyword) params.set('q', keyword);
  params.set('limit', String(limit));
  return fetchJson<FileSearchPage>(`/api/files?${params.toString()}`);
}

export interface ImportFileResult {
  id: number;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  error?: string;
  summary?: ImportSummary;
}

export interface ImportFilesResponse {
  results: ImportFileResult[];
}

export async function importFiles(ids: number[]): Promise<ImportFilesResponse> {
  return requestJson<ImportFilesResponse>('/api/files/import', jsonInit('POST', { ids }));
}
