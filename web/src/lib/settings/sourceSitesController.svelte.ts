import {
  createSourceSite,
  deleteSourceSite,
  updateSourceSite,
  type ConfigResponse,
  type IntegrationTestTarget,
} from '../api';
import {
  buildSitePatchFromDraft,
  computeDirtySourceSites,
  createEmptySiteDraft,
  isCreateSiteDraftDirty,
  parseConfigApiError,
  sourceSiteDraftFromView,
  validateNewSiteId,
  type SourceSiteDraft,
} from '../settingsState';
import { toasts } from '../toast.svelte';

export interface SourceSitesControllerDeps {
  getConfig: () => ConfigResponse | null;
  setConfig: (data: ConfigResponse) => void;
  getSitesDraft: () => SourceSiteDraft[];
  setSitesDraft: (sites: SourceSiteDraft[]) => void;
  isLoading: () => boolean;
  isRefreshing: () => boolean;
  clearIntegrationResult: (key: IntegrationTestTarget) => void;
}

export function createSourceSitesController(deps: SourceSitesControllerDeps) {
  let savingSites = $state<Record<string, boolean>>({});
  let siteErrors = $state<Record<string, string>>({});
  let siteFieldErrors = $state<Record<string, Record<string, string>>>({});
  let deletingSiteId = $state<string | null>(null);
  let createSiteDraft = $state<SourceSiteDraft | null>(null);
  let creatingSite = $state(false);
  let createSiteError = $state('');
  let createSiteFieldErrors = $state<Record<string, string>>({});

  const dirtySites = $derived(computeDirtySourceSites(deps.getConfig(), deps.getSitesDraft()));
  const createSiteDirty = $derived(
    createSiteDraft !== null && isCreateSiteDraftDirty(createSiteDraft),
  );
  const isBusy = $derived(
    Object.values(savingSites).some(Boolean) || creatingSite || deletingSiteId !== null,
  );

  function siteDisplayName(siteId: string): string {
    const found = deps.getConfig()?.sections.sources.sites.find((s) => s.id === siteId);
    return found?.name || siteId;
  }

  function clearSiteErrors(siteId: string) {
    const nextErr = { ...siteErrors };
    delete nextErr[siteId];
    siteErrors = nextErr;
    const nextField = { ...siteFieldErrors };
    delete nextField[siteId];
    siteFieldErrors = nextField;
  }

  function resetTransientState() {
    siteErrors = {};
    siteFieldErrors = {};
    createSiteDraft = null;
    createSiteError = '';
    createSiteFieldErrors = {};
  }

  function syncSitesFromConfig(data: ConfigResponse, preserveOtherDirty: boolean) {
    const currentSites = deps.getSitesDraft();
    const currentDirty = preserveOtherDirty
      ? computeDirtySourceSites(deps.getConfig(), currentSites)
      : {};
    const existingDraftById = new Map(currentSites.map((s) => [s.site_id, s]));
    const merged = data.sections.sources.sites.map((view) => {
      if (preserveOtherDirty && currentDirty[view.id]) {
        const preserved = existingDraftById.get(view.id);
        if (preserved) return preserved;
      }
      return sourceSiteDraftFromView(view);
    });
    deps.setSitesDraft(merged);
  }

  function resetSite(siteId: string) {
    const config = deps.getConfig();
    if (deps.isLoading() || !config) return;
    const serverSite = config.sections.sources.sites.find((s) => s.id === siteId);
    if (!serverSite) return;
    deps.setSitesDraft(
      deps
        .getSitesDraft()
        .map((s) => (s.site_id === siteId ? sourceSiteDraftFromView(serverSite) : s)),
    );
    clearSiteErrors(siteId);
  }

  async function submitSite(siteId: string, event: SubmitEvent) {
    event.preventDefault();
    if (deps.isLoading() || savingSites[siteId] || deletingSiteId) return;
    const draft = deps.getSitesDraft().find((s) => s.site_id === siteId);
    if (!draft) return;

    const label = draft.name.trim() || siteId;
    const payload = buildSitePatchFromDraft(draft, false);
    savingSites = { ...savingSites, [siteId]: true };
    clearSiteErrors(siteId);
    try {
      const updated = await updateSourceSite(siteId, payload);
      deps.setConfig(updated);
      syncSitesFromConfig(updated, true);
      deps.clearIntegrationResult(`site:${siteId}`);
      toasts.success(`已保存「${label}」配置，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      siteErrors = { ...siteErrors, [siteId]: parsed.summary };
      siteFieldErrors = { ...siteFieldErrors, [siteId]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      const nextSaving = { ...savingSites };
      delete nextSaving[siteId];
      savingSites = nextSaving;
    }
  }

  function openCreateSite() {
    if (deps.isLoading() || deps.isRefreshing() || creatingSite) return;
    const existing = deps.getConfig()?.sections.sources.sites ?? [];
    createSiteDraft = createEmptySiteDraft('pan1', existing);
    createSiteError = '';
    createSiteFieldErrors = {};
  }

  function cancelCreateSite() {
    if (creatingSite) return;
    createSiteDraft = null;
    createSiteError = '';
    createSiteFieldErrors = {};
  }

  async function submitCreateSite(event: SubmitEvent) {
    event.preventDefault();
    if (!createSiteDraft || deps.isLoading() || creatingSite) return;
    const draft = createSiteDraft;
    const existingIds = deps.getConfig()?.sections.sources.sites.map((s) => s.id) ?? [];
    const idError = validateNewSiteId(draft.site_id, existingIds);
    if (idError) {
      createSiteFieldErrors = { id: idError };
      createSiteError = idError;
      return;
    }

    const label = draft.name.trim() || draft.site_id.trim();
    const payload = buildSitePatchFromDraft(draft, true);
    creatingSite = true;
    createSiteError = '';
    createSiteFieldErrors = {};
    try {
      const updated = await createSourceSite(payload);
      deps.setConfig(updated);
      createSiteDraft = null;
      syncSitesFromConfig(updated, true);
      toasts.success(`已添加分享站点「${label}」，已立即生效`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      createSiteError = parsed.summary;
      createSiteFieldErrors = parsed.fieldErrors;
      toasts.error(`添加分享站点失败: ${parsed.summary}`);
    } finally {
      creatingSite = false;
    }
  }

  async function handleDeleteSite(siteId: string) {
    if (deps.isLoading() || deletingSiteId || savingSites[siteId]) return;
    const label = siteDisplayName(siteId);
    deletingSiteId = siteId;
    clearSiteErrors(siteId);
    try {
      const updated = await deleteSourceSite(siteId);
      deps.setConfig(updated);
      syncSitesFromConfig(updated, true);
      deps.clearIntegrationResult(`site:${siteId}`);
      toasts.success(`已删除分享站点「${label}」`);
    } catch (err) {
      const parsed = parseConfigApiError(err);
      siteErrors = { ...siteErrors, [siteId]: parsed.summary };
      toasts.error(`删除「${label}」失败: ${parsed.summary}`);
    } finally {
      deletingSiteId = null;
    }
  }

  return {
    get dirtySites() {
      return dirtySites;
    },
    get savingSites() {
      return savingSites;
    },
    get siteErrors() {
      return siteErrors;
    },
    get siteFieldErrors() {
      return siteFieldErrors;
    },
    get deletingSiteId() {
      return deletingSiteId;
    },
    get createSiteDraft() {
      return createSiteDraft;
    },
    set createSiteDraft(value: SourceSiteDraft | null) {
      createSiteDraft = value;
    },
    get createSiteDirty() {
      return createSiteDirty;
    },
    get creatingSite() {
      return creatingSite;
    },
    get createSiteError() {
      return createSiteError;
    },
    get createSiteFieldErrors() {
      return createSiteFieldErrors;
    },
    get isBusy() {
      return isBusy;
    },
    siteDisplayName,
    resetTransientState,
    resetSite,
    submitSite,
    openCreateSite,
    cancelCreateSite,
    submitCreateSite,
    handleDeleteSite,
  };
}
