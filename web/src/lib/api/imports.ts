import { fetchJson } from './client';

export interface ImportRecordPage {
  items: ImportListItem[];
  next_cursor: number | null;
}

export interface ImportRecordError {
  kind: string;
  message: string;
}

export interface ImportListItem {
  id: number;
  source_kind: string;
  source: string;
  status: string;
  title: string;
  year: string;
  season?: number;
  episode_summary?: string;
  total_size: number;
  cost_ms: number;
  created_at: string;
  finished_at: string | null;
  error?: ImportRecordError | null;
}

export interface ImportEpisodeOutcome {
  episode: number;
  succeeded: boolean;
}

export type ImportSummaryItem =
  | {
      type: 'movie';
      title: string;
      year: string;
      size: number;
      cost_ms: number;
      succeeded: boolean;
    }
  | {
      type: 'tv';
      name: string;
      year: string;
      season: number;
      episodes: ImportEpisodeOutcome[];
      missing_episodes: number[];
      max_episode_number: number;
      number_of_episodes: number;
      total_size: number;
      cost_ms: number;
    }
  | {
      type: 'skipped';
      files: string[];
    };

export interface ImportSummary {
  items: ImportSummaryItem[];
  total_size: number;
  total_cost_ms: number;
  skipped_files: string[];
}

export interface ImportDetail {
  id: number;
  source_kind: string;
  source: string;
  status: string;
  summary: ImportSummary | null;
  error: ImportRecordError | null;
  created_at: string;
  updated_at: string;
  finished_at: string | null;
}

export interface ListImportsFilter {
  status?: string;
  source_kind?: string;
  since?: string;
  until?: string;
  cursor?: number;
  limit?: number;
}

export async function listImports(filter: ListImportsFilter): Promise<ImportRecordPage> {
  const params = new URLSearchParams();
  if (filter.status) params.set('status', filter.status);
  if (filter.source_kind) params.set('source_kind', filter.source_kind);
  if (filter.since) params.set('since', filter.since);
  if (filter.until) params.set('until', filter.until);
  if (filter.cursor !== undefined) params.set('cursor', String(filter.cursor));
  if (filter.limit !== undefined) params.set('limit', String(filter.limit));
  const qs = params.toString();
  return fetchJson<ImportRecordPage>(qs ? `/api/imports?${qs}` : '/api/imports');
}

export async function getImport(id: number): Promise<ImportDetail> {
  return fetchJson<ImportDetail>(`/api/imports/${encodeURIComponent(id)}`);
}
