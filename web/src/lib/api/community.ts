import { fetchJson, jsonInit, requestJson } from './client';
import type { ImportSummary } from './imports';

export interface CommunityThreadPage {
  items: CommunityThread[];
}

export interface CommunityThread {
  tid: number;
  title: string;
  tags: string[];
  author: string;
  posted_at: string;
  comments: number;
  likes: number;
  url: string;
}

export async function searchCommunityThreads(keyword: string, limit: number): Promise<CommunityThreadPage> {
  const params = new URLSearchParams();
  if (keyword) params.set('q', keyword);
  params.set('limit', String(limit));
  return fetchJson<CommunityThreadPage>(`/api/community/threads?${params.toString()}`);
}

export interface CommunityImportResult {
  tid: number;
  thread_title: string;
  share_url?: string;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export interface CommunityImportResponse {
  results: CommunityImportResult[];
}

export async function importCommunityThreads(tids: number[]): Promise<CommunityImportResponse> {
  return requestJson<CommunityImportResponse>('/api/community/threads/import', jsonInit('POST', { tids }));
}
