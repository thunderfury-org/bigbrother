import type {
  BuiltinIntegrationTestTarget,
  ConfigResponse,
  EditableConfigSection,
} from '../api';
import {
  parseSettingsGroupParam,
  type DriveModalTarget,
  type SettingsGroupId,
} from '../settingsState';

export function readInitialUrlParams(): { section: SettingsGroupId; drive: string | null } {
  if (typeof window === 'undefined') {
    return { section: 'drives', drive: null };
  }
  const params = new URLSearchParams(window.location.search);
  return {
    section: parseSettingsGroupParam(params.get('section')),
    drive: params.get('drive')?.trim() || null,
  };
}

export function writeUrlState(group: SettingsGroupId, driveModal: DriveModalTarget | null): void {
  if (typeof window === 'undefined') return;
  const url = new URL(window.location.href);
  if (group === 'drives') {
    url.searchParams.delete('section');
  } else {
    url.searchParams.set('section', group);
  }
  if (group === 'drives' && driveModal) {
    url.searchParams.set('drive', driveModal);
  } else {
    url.searchParams.delete('drive');
  }
  window.history.replaceState(
    window.history.state,
    '',
    `${url.pathname}${url.search}${url.hash}`,
  );
}

export function resolveDriveModalFromConfig(
  data: ConfigResponse,
  preferred: string | null,
): DriveModalTarget | null {
  if (!preferred || preferred === 'overview') return null;
  if (preferred === 'new') return 'new';
  if (data.sections.drives.some((d) => d.id === preferred)) {
    return preferred;
  }
  return null;
}

export function parseIntegerValue(
  raw: string | number,
  label: string,
): { value: number } | { error: string } {
  const trimmed = String(raw).trim();
  if (!/^-?\d+$/.test(trimmed)) {
    return { error: `${label}必须是整数` };
  }
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed)) {
    return { error: `${label}数值超出安全整数范围` };
  }
  return { value: parsed };
}

export function builtinTargetSection(target: BuiltinIntegrationTestTarget): EditableConfigSection {
  switch (target) {
    case 'sources.telegram':
      return 'sources.telegram';
    case 'tmdb':
    case 'llm':
      return 'metadata';
    case 'emby':
      return 'media.emby';
  }
}
