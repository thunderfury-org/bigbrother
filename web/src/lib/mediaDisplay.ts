import type {
  LibrarySyncStatusName,
  MediaDirDeleteItem,
  MediaDirItem,
  MediaDriveBadge,
  MediaSyncConflict,
  ShadowedDriveFileView,
} from './api';
import { driveProviderLabel } from './settingsState';

export function formatDriveBadge(badge: MediaDriveBadge): string {
  const name = badge.drive_name.trim() || badge.drive_id;
  return badge.provider ? `${name} · ${driveProviderLabel(badge.provider)}` : name;
}

export function formatMediaTypeLabel(mediaType: 'movie' | 'tv'): string {
  return mediaType === 'movie' ? '电影' : '剧集';
}

export function formatSyncStatusLabel(status: LibrarySyncStatusName): string {
  switch (status) {
    case 'running':
      return '同步中';
    case 'succeeded':
      return '已完成';
    case 'failed':
      return '失败';
    case 'idle':
      return '待同步';
  }
}

export function formatEpisodeCode(
  seasonNumber: number | null,
  episodeNumber: number | null,
  secondEpisodeNumber?: number | null,
): string {
  if (seasonNumber == null || episodeNumber == null) return '';
  const s = String(seasonNumber).padStart(2, '0');
  const e1 = String(episodeNumber).padStart(2, '0');
  if (secondEpisodeNumber != null && secondEpisodeNumber > episodeNumber) {
    const e2 = String(secondEpisodeNumber).padStart(2, '0');
    return `S${s}E${e1}-E${e2}`;
  }
  return `S${s}E${e1}`;
}

export function formatConflictTarget(conflict: MediaSyncConflict): string {
  const kind = formatMediaTypeLabel(conflict.media_type);
  const role = conflict.file_role === 'video' ? '视频' : '字幕';
  if (
    conflict.media_type === 'tv' &&
    conflict.season_number != null &&
    conflict.episode_number != null
  ) {
    return `${kind} · TMDB #${conflict.tmdb_id} · ${formatEpisodeCode(conflict.season_number, conflict.episode_number)} · ${role}`;
  }
  return `${kind} · TMDB #${conflict.tmdb_id} · ${role}`;
}

export function formatShadowedLocation(view: ShadowedDriveFileView): string {
  const role = view.file_role === 'video' ? '视频' : '字幕';
  const ep = formatEpisodeCode(view.season_number, view.episode_number);
  return ep ? `${view.media_title} · ${ep} · ${role}` : `${view.media_title} · ${role}`;
}

export function buildMediaDeletePayloadItem(
  item: MediaDirItem,
  resolvedPath: string,
): MediaDirDeleteItem {
  const payload: MediaDirDeleteItem = {
    dir_id: item.dir_id,
    relative_path: resolvedPath,
  };
  if (item.media_item_id !== undefined) {
    payload.media_item_id = item.media_item_id;
  }
  if (item.media_type !== undefined) {
    payload.media_type = item.media_type;
  }
  if (item.tmdb_id !== undefined) {
    payload.tmdb_id = item.tmdb_id;
  }
  return payload;
}
