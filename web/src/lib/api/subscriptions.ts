import { fetchJson, jsonInit, postJsonEmpty, requestJson, requestVoid } from './client';
import type { ImportSummary } from './imports';

export interface SubscriptionItem {
  id: number;
  tmdb_id: number;
  media_type: string;
  title_zh: string | null;
  title_en: string | null;
  year: string | null;
  poster_path: string | null;
  overview: string | null;
  create_time: string;
  update_time: string;
}

export interface SubscriptionListResponse {
  items: SubscriptionItem[];
}

export interface CandidateItem {
  tmdb_id: number;
  media_type: string;
  title: string;
  original_title: string;
  year: string | null;
  poster_path: string | null;
  overview: string | null;
}

export interface CandidatesResponse {
  candidates: CandidateItem[];
}

export interface CreateSubscriptionInput {
  tmdb_id: number;
  media_type: string;
  title_zh?: string;
  title_en?: string;
  year?: string;
  poster_path?: string;
  overview?: string;
}

export async function listSubscriptions(): Promise<SubscriptionListResponse> {
  return fetchJson<SubscriptionListResponse>('/api/subscriptions');
}

export async function searchCandidates(query: string): Promise<CandidatesResponse> {
  const params = new URLSearchParams({ query });
  return fetchJson<CandidatesResponse>(`/api/subscriptions/candidates?${params.toString()}`);
}

export async function createSubscription(input: CreateSubscriptionInput): Promise<{ id: number }> {
  return requestJson<{ id: number }>('/api/subscriptions', jsonInit('POST', input));
}

export async function deleteSubscription(id: number): Promise<void> {
  return requestVoid(`/api/subscriptions/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

export interface SubscriptionRescanResult {
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export async function rescanSubscription(id: number): Promise<SubscriptionRescanResult> {
  return postJsonEmpty<SubscriptionRescanResult>(
    `/api/subscriptions/${encodeURIComponent(id)}/rescan`,
  );
}
