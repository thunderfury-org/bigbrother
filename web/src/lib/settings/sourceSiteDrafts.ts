import type {
  SourceSitePatch,
  SourceSiteProviderKind,
  SourceSiteView,
} from '../api';
import {
  UNCONFIGURED_SECRET,
  createSecretFieldState,
  isSecretFieldDirty,
  toSecretUpdate,
  type SecretFieldState,
} from './secrets';

export const DEFAULT_PAN1_BASE_URL = 'https://123panfx.com';
export const DEFAULT_PAN1_REPLY_MESSAGE = '感谢分享，太棒了！';

export function sourceSiteProviderLabel(provider: SourceSiteProviderKind): string {
  switch (provider) {
    case 'pan1':
      return '123 分享社区';
  }
}

export function suggestSiteId(
  provider: SourceSiteProviderKind,
  existingIds: readonly string[],
): string {
  const taken = new Set(existingIds.map((id) => id.trim()));
  const base = `${provider}-main`;
  if (!taken.has(base)) {
    return base;
  }
  let suffix = 2;
  while (taken.has(`${provider}-${suffix}`)) {
    suffix += 1;
  }
  return `${provider}-${suffix}`;
}

export function suggestSiteName(
  provider: SourceSiteProviderKind,
  existingSites: readonly { provider: SourceSiteProviderKind }[],
): string {
  const base = sourceSiteProviderLabel(provider);
  const count = existingSites.filter((s) => s.provider === provider).length;
  return count === 0 ? base : `${base} ${count + 1}`;
}

export function validateNewSiteId(
  rawId: string,
  existingIds: readonly string[],
): string | null {
  const id = rawId.trim();
  if (!id) {
    return '站点 ID 不能为空';
  }
  if (id.length > 64 || !/^[A-Za-z0-9_-]+$/.test(id)) {
    return '站点 ID 须为 1 至 64 位字母、数字、下划线或连字符';
  }
  if (id === 'reorder') {
    return '站点 ID 不能为保留字 reorder';
  }
  if (existingIds.includes(id)) {
    return `站点 ID "${id}" 已存在`;
  }
  return null;
}

export interface SourceSiteDraft {
  site_id: string;
  exists: boolean;
  provider: SourceSiteProviderKind;
  name: string;
  enabled: boolean;
  base_url: string;
  cookie: SecretFieldState;
  reply_message: string;
}

export function sourceSiteDraftFromView(site: SourceSiteView): SourceSiteDraft {
  return {
    site_id: site.id,
    exists: true,
    provider: site.provider,
    name: site.name,
    enabled: site.enabled,
    base_url: site.base_url,
    cookie: createSecretFieldState(site.cookie),
    reply_message: site.reply_message,
  };
}

export function createEmptySiteDraft(
  provider: SourceSiteProviderKind,
  existingSites: readonly { id: string; provider: SourceSiteProviderKind }[],
): SourceSiteDraft {
  return {
    site_id: suggestSiteId(
      provider,
      existingSites.map((s) => s.id),
    ),
    exists: false,
    provider,
    name: suggestSiteName(provider, existingSites),
    enabled: true,
    base_url: DEFAULT_PAN1_BASE_URL,
    cookie: createSecretFieldState(UNCONFIGURED_SECRET),
    reply_message: DEFAULT_PAN1_REPLY_MESSAGE,
  };
}

export function isCreateSiteDraftDirty(draft: SourceSiteDraft): boolean {
  return (
    draft.base_url.trim() !== DEFAULT_PAN1_BASE_URL ||
    draft.reply_message.trim() !== DEFAULT_PAN1_REPLY_MESSAGE ||
    isSecretFieldDirty(draft.cookie, true)
  );
}

export function buildSitePatchFromDraft(
  draft: SourceSiteDraft,
  includeId: boolean,
): SourceSitePatch {
  return {
    ...(includeId ? { id: draft.site_id.trim() } : {}),
    name: draft.name,
    provider: draft.provider,
    enabled: draft.enabled,
    base_url: draft.base_url,
    cookie: toSecretUpdate(draft.cookie, true),
    reply_message: draft.reply_message,
  };
}

export function isSiteDraftDirty(site: SourceSiteView, draft: SourceSiteDraft): boolean {
  return (
    draft.name !== site.name ||
    draft.enabled !== site.enabled ||
    draft.base_url !== site.base_url ||
    draft.reply_message !== site.reply_message ||
    isSecretFieldDirty(draft.cookie, true)
  );
}

export function computeDirtySourceSites(
  config: { sections: { sources: { sites: SourceSiteView[] } } } | null,
  siteDrafts: readonly SourceSiteDraft[],
): Record<string, boolean> {
  if (!config) return {};
  const byId = new Map(config.sections.sources.sites.map((s) => [s.id, s]));
  const result: Record<string, boolean> = {};
  for (const draft of siteDrafts) {
    const serverSite = byId.get(draft.site_id);
    result[draft.site_id] = serverSite ? isSiteDraftDirty(serverSite, draft) : true;
  }
  return result;
}
