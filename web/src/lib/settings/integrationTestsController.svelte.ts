import {
  testIntegrationConnection,
  testNotificationConnection,
  testSourceSiteConnection,
  type BuiltinIntegrationTestTarget,
  type EditableConfigSection,
  type IntegrationCheckResult,
  type IntegrationTestTarget,
} from '../api';
import { integrationDisplayName, parseIntegrationCheckError } from '../settingsState';
import { toasts } from '../toast.svelte';
import { builtinTargetSection } from './settingsUrl';

export interface IntegrationTestsControllerDeps {
  isLoading: () => boolean;
  isSectionSaving: (section: EditableConfigSection) => boolean;
  isSectionDirty: (section: EditableConfigSection) => boolean;
  isSiteSaving: (siteId: string) => boolean;
  isSiteDirty: (siteId: string) => boolean;
  isNotificationSaving: (channelId: string) => boolean;
  isNotificationDirty: (channelId: string) => boolean;
  getSiteDisplayName: (siteId: string) => string;
  getNotificationDisplayName: (channelId: string) => string;
}

export function createIntegrationTestsController(deps: IntegrationTestsControllerDeps) {
  let testingIntegration = $state<Partial<Record<IntegrationTestTarget, boolean>>>({});
  let integrationResults = $state<Partial<Record<IntegrationTestTarget, IntegrationCheckResult>>>({});

  function clearIntegrationResult(key: IntegrationTestTarget) {
    if (!integrationResults[key]) return;
    const nextResults = { ...integrationResults };
    delete nextResults[key];
    integrationResults = nextResults;
  }

  function clearStaleIntegrationResultsForSection(section: EditableConfigSection) {
    const nextResults = { ...integrationResults };
    let changed = false;
    if (section === 'sources.telegram' && nextResults['sources.telegram']) {
      delete nextResults['sources.telegram'];
      changed = true;
    } else if (section === 'metadata') {
      if (nextResults.tmdb) {
        delete nextResults.tmdb;
        changed = true;
      }
      if (nextResults.llm) {
        delete nextResults.llm;
        changed = true;
      }
    } else if (section === 'media.emby' && nextResults.emby) {
      delete nextResults.emby;
      changed = true;
    }
    if (changed) {
      integrationResults = nextResults;
    }
  }

  async function runCheck(
    key: IntegrationTestTarget,
    label: string,
    execute: () => Promise<IntegrationCheckResult>,
  ) {
    testingIntegration = { ...testingIntegration, [key]: true };
    try {
      const result = await execute();
      integrationResults = { ...integrationResults, [key]: result };
      toasts.success(result.message || `${label} 连接测试通过`);
    } catch (err) {
      const parsed = parseIntegrationCheckError(err);
      const fallbackResult: IntegrationCheckResult = parsed.result ?? {
        target: key,
        ok: false,
        checked_at: new Date().toISOString(),
        message: '连接测试失败',
        details: null,
        error: parsed.message,
      };
      integrationResults = { ...integrationResults, [key]: fallbackResult };
      toasts.error(`${label} 测试失败: ${parsed.message}`);
    } finally {
      testingIntegration = { ...testingIntegration, [key]: false };
    }
  }

  async function runIntegrationTest(target: BuiltinIntegrationTestTarget) {
    const section = builtinTargetSection(target);
    if (
      deps.isLoading() ||
      testingIntegration[target] ||
      deps.isSectionSaving(section) ||
      deps.isSectionDirty(section)
    ) {
      return;
    }
    await runCheck(target, integrationDisplayName(target), () => testIntegrationConnection(target));
  }

  async function runSiteTest(siteId: string) {
    const key: IntegrationTestTarget = `site:${siteId}`;
    if (
      deps.isLoading() ||
      testingIntegration[key] ||
      deps.isSiteSaving(siteId) ||
      deps.isSiteDirty(siteId)
    ) {
      return;
    }
    await runCheck(key, deps.getSiteDisplayName(siteId), () => testSourceSiteConnection(siteId));
  }

  async function runNotificationTest(channelId: string) {
    const key: IntegrationTestTarget = `notification:${channelId}`;
    if (
      deps.isLoading() ||
      testingIntegration[key] ||
      deps.isNotificationSaving(channelId) ||
      deps.isNotificationDirty(channelId)
    ) {
      return;
    }
    await runCheck(key, deps.getNotificationDisplayName(channelId), () =>
      testNotificationConnection(channelId),
    );
  }

  return {
    get testingIntegration() {
      return testingIntegration;
    },
    get integrationResults() {
      return integrationResults;
    },
    clearIntegrationResult,
    clearStaleIntegrationResultsForSection,
    runIntegrationTest,
    runSiteTest,
    runNotificationTest,
  };
}
