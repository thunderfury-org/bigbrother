import type {
  MediaDirDeleteItem,
  MediaDirItem,
  MediaDriveBadge,
  MediaSyncConflict,
} from './api';
import { driveProviderLabel } from './settingsState';

export function formatDriveBadge(badge: MediaDriveBadge): string {
  const name = badge.drive_name.trim() || badge.drive_id;
  return badge.provider ? `${name} · ${driveProviderLabel(badge.provider)}` : name;
}

export function formatConflictTarget(conflict: MediaSyncConflict): string {
  const kind = conflict.media_type === 'movie' ? '电影' : '剧集';
  const role = conflict.file_role === 'video' ? '视频' : '字幕';
  if (
    conflict.media_type === 'tv' &&
    conflict.season_number != null &&
    conflict.episode_number != null
  ) {
    const s = String(conflict.season_number).padStart(2, '0');
    const e = String(conflict.episode_number).padStart(2, '0');
    return `${kind} · TMDB #${conflict.tmdb_id} · S${s}E${e} · ${role}`;
  }
  return `${kind} · TMDB #${conflict.tmdb_id} · ${role}`;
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
