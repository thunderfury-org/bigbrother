<script lang="ts">
  import AlertTriangle from '@lucide/svelte/icons/triangle-alert';
  import CheckCircle2 from '@lucide/svelte/icons/check-circle-2';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import FolderCog from '@lucide/svelte/icons/folder-cog';
  import Sparkles from '@lucide/svelte/icons/sparkles';
  import Server from '@lucide/svelte/icons/server';
  import Lock from '@lucide/svelte/icons/lock';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Save from '@lucide/svelte/icons/save';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import {
    clearPan123AuthCache,
    getConfig,
    getPan123AuthStatus,
    reauthorizePan123Auth,
    testPan123Auth,
    updateConfigSection,
    type ConfigResponse,
    type ConfigSectionUpdateMap,
    type EditableConfigSection,
    type Pan123AuthStatus,
  } from '../lib/api';
  import {
    createSecretFieldState,
    driveAuthActionLabel,
    driveAuthBanner,
    driveAuthNeedsAttention,
    driveAuthStatusMeta,
    formatDriveTimestamp,
    parseConfigApiError,
    parseDriveAuthApiError,
    pendingRestartLabel,
    saveSectionToast,
    sectionReloadBadge,
    sectionTabId,
    toSecretUpdate,
    type ConfigSectionName,
    type SecretFieldState,
    type SettingsTabId,
  } from '../lib/settingsState';
  import SecretField from '../lib/SecretField.svelte';
  import Skeleton from '../lib/Skeleton.svelte';
  import { toasts } from '../lib/toast.svelte';

  let loading = $state(true);
  let loadError = $state('');
  let config = $state<ConfigResponse | null>(null);
  let activeTab = $state<SettingsTabId>('drives');

  let pan123Draft = $state({
    username: '',
    password: createSecretFieldState({ configured: false, preview: null }),
    auth_server_base_url: 'https://api.oplist.org',
  });

  let pan1Draft = $state({
    base_url: 'https://123panfx.com',
    cookie: createSecretFieldState({ configured: false, preview: null }),
    reply_message: '',
  });

  let pan115Draft = $state({
    request_interval_ms: '1500',
  });

  let libraryDraft = $state({
    remote_path: '',
    local_path: '',
  });

  let mediaServerDraft = $state({
    host: '0.0.0.0',
    port: '3100',
    advertise_base_url: '',
    strm_path_prefix: '/d',
  });

  let tmdbDraft = $state({
    api_key: createSecretFieldState({ configured: false, preview: null }),
  });

  let openaiDraft = $state({
    api_key: createSecretFieldState({ configured: false, preview: null }),
    base_url: '',
    model: '',
  });

  let telegramDraft = $state({
    bot_token: createSecretFieldState({ configured: false, preview: null }),
    user_id: '0',
    api_url: '',
  });

  let embyDraft = $state({
    enable: false,
    server_url: '',
    api_key: createSecretFieldState({ configured: false, preview: null }),
    local_prefix: '',
    emby_prefix: '',
  });

  let embyProxyDraft = $state({
    enable: false,
    host: '0.0.0.0',
    port: '8097',
    upstream_base_url: '',
    api_key: createSecretFieldState({ configured: false, preview: null }),
  });

  let saving = $state<Partial<Record<EditableConfigSection, boolean>>>({});
  let sectionError = $state<Partial<Record<EditableConfigSection, string>>>({});
  let fieldErrors = $state<Partial<Record<EditableConfigSection, Record<string, string>>>>({});

  let driveAuth = $state<Pan123AuthStatus | null>(null);
  let driveAuthLoading = $state(false);
  let driveAuthError = $state('');
  let driveAuthBusyAction = $state<'test' | 'reauthorize' | 'clear' | null>(null);

  const pendingRestartSections = $derived(config?.pending_restart_sections ?? []);
  const pendingRestartSummary = $derived(
    pendingRestartSections.map(pendingRestartLabel).join('、'),
  );
  const authAttentionBanner = $derived(driveAuthBanner(driveAuth));
  const authAttention = $derived(driveAuthNeedsAttention(driveAuth));

  function tabHasPendingRestart(tab: SettingsTabId): boolean {
    return pendingRestartSections.some((sec) => sectionTabId(sec) === tab);
  }

  function isPendingRestart(section: string): boolean {
    return pendingRestartSections.includes(section);
  }

  function clearErrors(section: EditableConfigSection) {
    sectionError = { ...sectionError, [section]: '' };
    fieldErrors = { ...fieldErrors, [section]: {} };
  }

  function syncSectionDraft(section: EditableConfigSection, data: ConfigResponse) {
    const s = data.sections;
    switch (section) {
      case 'pan123':
        pan123Draft = {
          username: s.pan123.username,
          password: createSecretFieldState(s.pan123.password),
          auth_server_base_url: s.pan123.auth_server_base_url,
        };
        break;
      case 'pan1':
        pan1Draft = {
          base_url: s.pan1.base_url,
          cookie: createSecretFieldState(s.pan1.cookie),
          reply_message: s.pan1.reply_message,
        };
        break;
      case 'pan115':
        pan115Draft = {
          request_interval_ms: String(s.pan115.request_interval_ms),
        };
        break;
      case 'library':
        libraryDraft = {
          remote_path: s.library.remote_path,
          local_path: s.library.local_path,
        };
        break;
      case 'media_server':
        mediaServerDraft = {
          host: s.media_server.host,
          port: String(s.media_server.port),
          advertise_base_url: s.media_server.advertise_base_url ?? '',
          strm_path_prefix: s.media_server.strm_path_prefix,
        };
        break;
      case 'tmdb':
        tmdbDraft = {
          api_key: createSecretFieldState(s.tmdb.api_key),
        };
        break;
      case 'openai':
        openaiDraft = {
          api_key: createSecretFieldState(s.openai.api_key),
          base_url: s.openai.base_url,
          model: s.openai.model,
        };
        break;
      case 'telegram':
        telegramDraft = {
          bot_token: createSecretFieldState(s.telegram.bot_token),
          user_id: String(s.telegram.user_id),
          api_url: s.telegram.api_url ?? '',
        };
        break;
      case 'emby':
        embyDraft = {
          enable: s.emby.enable,
          server_url: s.emby.server_url ?? '',
          api_key: createSecretFieldState(s.emby.api_key),
          local_prefix: s.emby.path_mapping.local_prefix,
          emby_prefix: s.emby.path_mapping.emby_prefix,
        };
        break;
      case 'emby_proxy':
        embyProxyDraft = {
          enable: s.emby_proxy.enable,
          host: s.emby_proxy.host,
          port: String(s.emby_proxy.port),
          upstream_base_url: s.emby_proxy.upstream_base_url ?? '',
          api_key: createSecretFieldState(s.emby_proxy.api_key),
        };
        break;
    }
    clearErrors(section);
  }

  function syncAllDrafts(data: ConfigResponse) {
    const sections: EditableConfigSection[] = [
      'pan123',
      'pan1',
      'pan115',
      'library',
      'media_server',
      'tmdb',
      'openai',
      'telegram',
      'emby',
      'emby_proxy',
    ];
    for (const sec of sections) {
      syncSectionDraft(sec, data);
    }
  }

  async function loadDriveAuthStatus() {
    driveAuthLoading = true;
    driveAuthError = '';
    try {
      driveAuth = await getPan123AuthStatus();
    } catch (err) {
      const parsed = parseDriveAuthApiError(err);
      driveAuthError = parsed.message;
    } finally {
      driveAuthLoading = false;
    }
  }

  async function loadConfig() {
    loading = true;
    loadError = '';
    const [configResult] = await Promise.all([
      (async () => {
        try {
          const data = await getConfig();
          config = data;
          syncAllDrafts(data);
        } catch (err) {
          const parsed = parseConfigApiError(err);
          loadError = parsed.summary;
          toasts.error(`加载配置失败: ${parsed.summary}`);
        }
      })(),
      loadDriveAuthStatus(),
    ]);
    void configResult;
    loading = false;
  }

  async function runDriveAuthAction(action: 'test' | 'reauthorize' | 'clear') {
    if (driveAuthBusyAction || driveAuthLoading) return;
    driveAuthBusyAction = action;
    driveAuthError = '';
    try {
      let next: Pan123AuthStatus;
      if (action === 'test') {
        next = await testPan123Auth();
        driveAuth = next;
        toasts.success(next.last_check?.message || '123 云盘连接测试通过');
      } else if (action === 'reauthorize') {
        next = await reauthorizePan123Auth();
        driveAuth = next;
        toasts.success(next.last_check?.message || '123 云盘重新授权成功');
      } else {
        next = await clearPan123AuthCache();
        driveAuth = next;
        toasts.success('已清除 123 云盘令牌与目录缓存（已保留 Drive Credential）');
      }
    } catch (err) {
      const parsed = parseDriveAuthApiError(err);
      if (parsed.driveAuth) {
        driveAuth = parsed.driveAuth;
      }
      driveAuthError = parsed.message;
      const label =
        action === 'test'
          ? '测试连接失败'
          : action === 'reauthorize'
            ? '重新授权失败'
            : '清除缓存失败';
      toasts.error(`123 云盘${label}: ${parsed.message}`);
    } finally {
      driveAuthBusyAction = null;
    }
  }

  function parseIntegerField(
    section: EditableConfigSection,
    field: string,
    raw: string | number,
    label: string,
  ): number | null {
    const trimmed = String(raw).trim();
    if (!/^-?\d+$/.test(trimmed)) {
      const message = `${label}必须是整数`;
      sectionError = { ...sectionError, [section]: `${field}: ${message}` };
      fieldErrors = { ...fieldErrors, [section]: { [field]: message } };
      return null;
    }
    const parsed = Number(trimmed);
    if (!Number.isSafeInteger(parsed)) {
      const message = `${label}数值超出安全整数范围`;
      sectionError = { ...sectionError, [section]: `${field}: ${message}` };
      fieldErrors = { ...fieldErrors, [section]: { [field]: message } };
      return null;
    }
    return parsed;
  }

  async function saveSection<K extends EditableConfigSection>(
    section: K,
    label: string,
    payload: ConfigSectionUpdateMap[K],
  ) {
    if (saving[section]) return;
    saving = { ...saving, [section]: true };
    clearErrors(section);
    try {
      const updated = await updateConfigSection(section, payload);
      config = updated;
      syncSectionDraft(section, updated);
      const toast = saveSectionToast(section, label, updated.pending_restart_sections);
      if (toast.kind === 'warning') {
        toasts.warning(toast.message);
      } else {
        toasts.success(toast.message);
      }
      if (section === 'pan123') {
        await loadDriveAuthStatus();
      }
    } catch (err) {
      const parsed = parseConfigApiError(err);
      sectionError = { ...sectionError, [section]: parsed.summary };
      fieldErrors = { ...fieldErrors, [section]: parsed.fieldErrors };
      toasts.error(`保存「${label}」失败: ${parsed.summary}`);
    } finally {
      saving = { ...saving, [section]: false };
    }
  }

  function resetSection(section: EditableConfigSection) {
    if (!config) return;
    syncSectionDraft(section, config);
  }

  function submitPan123(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('pan123', '123 云盘', {
      username: pan123Draft.username,
      password: toSecretUpdate(pan123Draft.password, false),
      auth_server_base_url: pan123Draft.auth_server_base_url,
    });
  }

  function submitPan1(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('pan1', '123 分享社区', {
      base_url: pan1Draft.base_url,
      cookie: toSecretUpdate(pan1Draft.cookie, true),
      reply_message: pan1Draft.reply_message,
    });
  }

  function submitPan115(event: SubmitEvent) {
    event.preventDefault();
    const interval = parseIntegerField(
      'pan115',
      'request_interval_ms',
      pan115Draft.request_interval_ms,
      '请求间隔',
    );
    if (interval === null) return;
    void saveSection('pan115', '115 分享解析', {
      request_interval_ms: interval,
    });
  }

  function submitLibrary(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('library', '媒体库路径', {
      remote_path: libraryDraft.remote_path,
      local_path: libraryDraft.local_path,
    });
  }

  function submitMediaServer(event: SubmitEvent) {
    event.preventDefault();
    const port = parseIntegerField('media_server', 'port', mediaServerDraft.port, '端口');
    if (port === null) return;
    void saveSection('media_server', 'Media Server', {
      host: mediaServerDraft.host,
      port,
      advertise_base_url: mediaServerDraft.advertise_base_url.trim() || null,
      strm_path_prefix: mediaServerDraft.strm_path_prefix,
    });
  }

  function submitTmdb(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('tmdb', 'TMDB 元数据', {
      api_key: toSecretUpdate(tmdbDraft.api_key, true),
    });
  }

  function submitOpenai(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('openai', 'OpenAI 标题解析', {
      api_key: toSecretUpdate(openaiDraft.api_key, true),
      base_url: openaiDraft.base_url,
      model: openaiDraft.model,
    });
  }

  function submitTelegram(event: SubmitEvent) {
    event.preventDefault();
    const userId = parseIntegerField('telegram', 'user_id', telegramDraft.user_id, 'User ID');
    if (userId === null) return;
    void saveSection('telegram', 'Telegram 机器人', {
      bot_token: toSecretUpdate(telegramDraft.bot_token, true),
      user_id: userId,
      api_url: telegramDraft.api_url.trim() || null,
    });
  }

  function submitEmby(event: SubmitEvent) {
    event.preventDefault();
    void saveSection('emby', 'Emby 增量通知', {
      enable: embyDraft.enable,
      server_url: embyDraft.server_url.trim() || null,
      api_key: toSecretUpdate(embyDraft.api_key, true),
      path_mapping: {
        local_prefix: embyDraft.local_prefix,
        emby_prefix: embyDraft.emby_prefix,
      },
    });
  }

  function submitEmbyProxy(event: SubmitEvent) {
    event.preventDefault();
    const port = parseIntegerField('emby_proxy', 'port', embyProxyDraft.port, '端口');
    if (port === null) return;
    void saveSection('emby_proxy', 'Emby 播放代理', {
      enable: embyProxyDraft.enable,
      host: embyProxyDraft.host,
      port,
      upstream_base_url: embyProxyDraft.upstream_base_url.trim() || null,
      api_key: toSecretUpdate(embyProxyDraft.api_key, true),
    });
  }

  $effect(() => {
    void loadConfig();
  });
</script>

<section class="settings-page">
  <header class="page-header">
    <div>
      <h1 class="page-title">
        <span>系统设置</span>
        {#if config}
          <span class="page-count mono">{config.config_path}</span>
        {/if}
      </h1>
    </div>
    <div class="page-actions">
      <button type="button" class="btn btn-ghost" disabled={loading} onclick={() => void loadConfig()}>
        <RefreshCw size={15} />
        <span>刷新配置</span>
      </button>
    </div>
  </header>

  {#if authAttentionBanner}
    <div
      class={authAttentionBanner.tone === 'danger' ? 'banner banner-error' : 'banner banner-warn'}
      role="status"
    >
      <AlertTriangle size={18} />
      <div class="banner-content banner-row">
        <div>
          <strong>{authAttentionBanner.title}</strong>
          <span>{authAttentionBanner.detail}</span>
        </div>
        {#if activeTab !== 'drives'}
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            onclick={() => (activeTab = 'drives')}
          >
            前往 123 云盘授权
          </button>
        {/if}
      </div>
    </div>
  {/if}

  {#if pendingRestartSections.length > 0}
    <div class="banner banner-warn" role="status">
      <AlertTriangle size={18} />
      <div class="banner-content">
        <strong>以下配置已保存至磁盘，需重启 BigBrother 服务后生效：{pendingRestartSummary}</strong>
        <span>如果将这些字段改回服务启动时的配置值并保存，此提醒会自动消失。</span>
      </div>
    </div>
  {/if}

  {#if loadError}
    <div class="banner banner-error" role="alert">
      <AlertTriangle size={18} />
      <div class="banner-content">
        <strong>无法读取配置：{loadError}</strong>
      </div>
    </div>
  {/if}

  {#snippet sectionBadge(section: ConfigSectionName)}
    {@const badge = sectionReloadBadge(section, pendingRestartSections)}
    <span
      class="section-pill"
      class:is-live={badge.kind === 'live'}
      class:is-warn={badge.kind === 'restart'}
      class:is-readonly={badge.kind === 'readonly'}
    >
      {badge.label}
    </span>
  {/snippet}

  {#if loading && !config}
    <div class="settings-grid">
      <div class="panel">
        <Skeleton width="40%" height="1.25rem" />
        <div class="skeleton-stack">
          <Skeleton width="100%" height="2.25rem" />
          <Skeleton width="100%" height="2.25rem" />
        </div>
      </div>
      <div class="panel">
        <Skeleton width="40%" height="1.25rem" />
        <div class="skeleton-stack">
          <Skeleton width="100%" height="2.25rem" />
          <Skeleton width="100%" height="2.25rem" />
        </div>
      </div>
    </div>
  {:else if config}
    <div class="tabs" role="tablist" aria-label="系统设置分区">
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'drives'}
        class="tab"
        class:is-active={activeTab === 'drives'}
        onclick={() => (activeTab = 'drives')}
      >
        <HardDrive size={15} />
        <span>网盘与社区认证</span>
        {#if authAttention}
          <span class="tab-dot" title="123 云盘未配置或尚未完成授权"></span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'media'}
        class="tab"
        class:is-active={activeTab === 'media'}
        onclick={() => (activeTab = 'media')}
      >
        <FolderCog size={15} />
        <span>媒体库与播放</span>
        {#if tabHasPendingRestart('media')}
          <span class="tab-dot" title="存在待重启生效的变更"></span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'metadata'}
        class="tab"
        class:is-active={activeTab === 'metadata'}
        onclick={() => (activeTab = 'metadata')}
      >
        <Sparkles size={15} />
        <span>元数据与通知</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'services'}
        class="tab"
        class:is-active={activeTab === 'services'}
        onclick={() => (activeTab = 'services')}
      >
        <Server size={15} />
        <span>服务与端口</span>
        {#if tabHasPendingRestart('services')}
          <span class="tab-dot" title="存在待重启生效的变更"></span>
        {/if}
      </button>
    </div>

    {#if activeTab === 'drives'}
      <div class="settings-grid">
        <form class="panel settings-card" novalidate onsubmit={submitPan123}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">123 云盘（Library Drive）</h2>
              <p class="card-desc">用于媒体导入落库、目录管理与直链解析。仅保存凭据，不会自动发起外网登录；修改账号或鉴权地址会自动清除旧授权与目录缓存。</p>
            </div>
            {@render sectionBadge('pan123')}
          </div>

          {#if sectionError.pan123}
            <div class="banner banner-error">{sectionError.pan123}</div>
          {/if}

          <div class="form-stack">
            <div class="field">
              <label class="field-label" for="pan123-username">账号（Username）</label>
              <input
                id="pan123-username"
                type="text"
                class="input"
                class:is-invalid={Boolean(fieldErrors.pan123?.username)}
                bind:value={pan123Draft.username}
                placeholder="13800000000"
              />
              {#if fieldErrors.pan123?.username}
                <p class="field-error">{fieldErrors.pan123.username}</p>
              {/if}
            </div>

            <SecretField
              id="pan123-password"
              label="密码（Password）"
              kind="password"
              field={pan123Draft.password}
              error={fieldErrors.pan123?.password}
              hint="密码严格写而不回显；编辑账号或鉴权地址时留空即可保持原密码。"
              onchange={(next: SecretFieldState) => (pan123Draft.password = next)}
            />

            <div class="field">
              <label class="field-label" for="pan123-auth-url">鉴权服务地址（Auth Server Base URL）</label>
              <input
                id="pan123-auth-url"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.pan123?.auth_server_base_url)}
                bind:value={pan123Draft.auth_server_base_url}
                placeholder="https://api.oplist.org"
              />
              {#if fieldErrors.pan123?.auth_server_base_url}
                <p class="field-error">{fieldErrors.pan123.auth_server_base_url}</p>
              {/if}
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.pan123}
              onclick={() => resetSection('pan123')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.pan123}>
              <Save size={14} />
              <span>{saving.pan123 ? '保存中...' : '保存 Pan123 配置'}</span>
            </button>
          </div>
        </form>

        <article class="panel settings-card" aria-label="123 云盘授权状态">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">123 云盘授权状态（Drive Authorization）</h2>
              <p class="card-desc">展示当前 Library Drive 授权与缓存状态，并支持手动测试连接、强制重新授权与清除令牌缓存（不返回明文令牌）。</p>
            </div>
            {#if driveAuth}
              {@const meta = driveAuthStatusMeta(driveAuth.status)}
              <span
                class="section-pill"
                class:is-live={meta.tone === 'ok'}
                class:is-warn={meta.tone === 'warn'}
                class:is-danger={meta.tone === 'danger'}
                class:is-readonly={meta.tone === 'muted'}
              >
                {meta.label}
              </span>
            {/if}
          </div>

          {#if driveAuthError && !driveAuth?.last_check?.error}
            <div class="banner banner-error" role="alert">{driveAuthError}</div>
          {/if}

          {#if driveAuthLoading && !driveAuth}
            <div class="skeleton-stack">
              <Skeleton width="100%" height="2.25rem" />
              <Skeleton width="100%" height="2.25rem" />
            </div>
          {:else if driveAuth}
            <dl class="readonly-grid">
              <div class="readonly-item">
                <dt>Drive Credential</dt>
                <dd>{driveAuth.credentials_configured ? '已配置' : '未配置'}</dd>
              </div>
              <div class="readonly-item">
                <dt>授权状态</dt>
                <dd>{driveAuthStatusMeta(driveAuth.status).label}</dd>
              </div>
              <div class="readonly-item">
                <dt>令牌过期时间</dt>
                <dd class="mono">{formatDriveTimestamp(driveAuth.expires_at)}</dd>
              </div>
              <div class="readonly-item">
                <dt>Refresh Token</dt>
                <dd>{driveAuth.has_refresh_token ? '已持有' : '未持有'}</dd>
              </div>
            </dl>

            {#if driveAuth.last_check}
              <div
                class="auth-check-box"
                class:is-ok={driveAuth.last_check.ok}
                class:is-fail={!driveAuth.last_check.ok}
              >
                <div class="auth-check-header">
                  <strong>
                    最近{driveAuthActionLabel(driveAuth.last_check.action)}：{driveAuth.last_check.ok ? '成功' : '失败'}
                  </strong>
                  <span class="mono">{formatDriveTimestamp(driveAuth.last_check.checked_at)}</span>
                </div>
                <p class="auth-check-msg">{driveAuth.last_check.message}</p>
                {#if driveAuth.last_check.error}
                  <p class="auth-check-err">{driveAuth.last_check.error}</p>
                {/if}
              </div>
            {:else}
              <div class="readonly-note">
                尚未执行过连接测试或重新授权。保存凭据后点击下方「测试连接」或「重新授权」即可验证访问状态。
              </div>
            {/if}
          {/if}

          <div class="card-actions auth-actions">
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={driveAuthBusyAction !== null || driveAuthLoading}
              onclick={() => void runDriveAuthAction('test')}
            >
              <CheckCircle2 size={14} />
              <span>{driveAuthBusyAction === 'test' ? '测试中...' : '测试连接'}</span>
            </button>
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={driveAuthBusyAction !== null || driveAuthLoading}
              onclick={() => void runDriveAuthAction('reauthorize')}
            >
              <RefreshCw size={14} />
              <span>{driveAuthBusyAction === 'reauthorize' ? '授权中...' : '重新授权'}</span>
            </button>
            <button
              type="button"
              class="btn btn-danger-ghost btn-sm"
              disabled={driveAuthBusyAction !== null || driveAuthLoading}
              onclick={() => void runDriveAuthAction('clear')}
            >
              <Trash2 size={14} />
              <span>{driveAuthBusyAction === 'clear' ? '清除中...' : '清除令牌缓存'}</span>
            </button>
          </div>
        </article>

        <form class="panel settings-card" novalidate onsubmit={submitPan1}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">123 分享社区（Community Source）</h2>
              <p class="card-desc">用于搜索社区帖子并在导入时回复解锁隐藏分享链接。</p>
            </div>
            {@render sectionBadge('pan1')}
          </div>

          {#if sectionError.pan1}
            <div class="banner banner-error">{sectionError.pan1}</div>
          {/if}

          <div class="form-stack">
            <div class="field">
              <label class="field-label" for="pan1-base-url">社区地址（Base URL）</label>
              <input
                id="pan1-base-url"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.pan1?.base_url)}
                bind:value={pan1Draft.base_url}
                placeholder="https://123panfx.com"
              />
              {#if fieldErrors.pan1?.base_url}
                <p class="field-error">{fieldErrors.pan1.base_url}</p>
              {/if}
            </div>

            <SecretField
              id="pan1-cookie"
              label="会话 Cookie"
              field={pan1Draft.cookie}
              error={fieldErrors.pan1?.cookie}
              onchange={(next: SecretFieldState) => (pan1Draft.cookie = next)}
            />

            <div class="field">
              <label class="field-label" for="pan1-reply">自动回复文案（Reply Message）</label>
              <input
                id="pan1-reply"
                type="text"
                class="input"
                bind:value={pan1Draft.reply_message}
                placeholder="感谢分享,太棒了！"
              />
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.pan1}
              onclick={() => resetSection('pan1')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.pan1}>
              <Save size={14} />
              <span>{saving.pan1 ? '保存中...' : '保存社区配置'}</span>
            </button>
          </div>
        </form>

        <form class="panel settings-card" novalidate onsubmit={submitPan115}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">115 分享解析（Pan115）</h2>
              <p class="card-desc">匿名解析公开 115 分享链接，可配置请求限流间隔以降低风控概率。</p>
            </div>
            {@render sectionBadge('pan115')}
          </div>

          {#if sectionError.pan115}
            <div class="banner banner-error">{sectionError.pan115}</div>
          {/if}

          <div class="form-stack">
            <div class="field">
              <label class="field-label" for="pan115-interval">请求最小间隔（毫秒，0 - 60000）</label>
              <input
                id="pan115-interval"
                type="number"
                min="0"
                max="60000"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.pan115?.request_interval_ms)}
                bind:value={pan115Draft.request_interval_ms}
              />
              {#if fieldErrors.pan115?.request_interval_ms}
                <p class="field-error">{fieldErrors.pan115.request_interval_ms}</p>
              {/if}
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.pan115}
              onclick={() => resetSection('pan115')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.pan115}>
              <Save size={14} />
              <span>{saving.pan115 ? '保存中...' : '保存 Pan115 配置'}</span>
            </button>
          </div>
        </form>
      </div>
    {:else if activeTab === 'media'}
      <div class="settings-grid">
        <form class="panel settings-card" novalidate onsubmit={submitLibrary}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">媒体库路径（Library）</h2>
              <p class="card-desc">配置 Pan123 远端媒体库根目录与本地 `.strm` 映射目录。</p>
            </div>
            {@render sectionBadge('library')}
          </div>

          {#if sectionError.library}
            <div class="banner banner-error">{sectionError.library}</div>
          {/if}

          <div class="form-stack">
            <div class="field">
              <label class="field-label" for="library-remote">远端路径（Remote Path）</label>
              <input
                id="library-remote"
                type="text"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.library?.remote_path)}
                bind:value={libraryDraft.remote_path}
                placeholder="/Media"
              />
              {#if fieldErrors.library?.remote_path}
                <p class="field-error">{fieldErrors.library.remote_path}</p>
              {/if}
            </div>

            <div class="field">
              <label class="field-label" for="library-local">本地路径（Local Path）</label>
              <input
                id="library-local"
                type="text"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.library?.local_path)}
                bind:value={libraryDraft.local_path}
                placeholder="/data/strm"
              />
              {#if fieldErrors.library?.local_path}
                <p class="field-error">{fieldErrors.library.local_path}</p>
              {/if}
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.library}
              onclick={() => resetSection('library')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.library}>
              <Save size={14} />
              <span>{saving.library ? '保存中...' : '保存媒体库路径'}</span>
            </button>
          </div>
        </form>

        <form
          class="panel settings-card"
          class:is-restart-pending={isPendingRestart('media_server')}
          novalidate
          onsubmit={submitMediaServer}
        >
          <div class="panel-header">
            <div>
              <h2 class="panel-title">本地 STRM 重定向服务（Media Server）</h2>
              <p class="card-desc">用于生成 `.strm` 下载重定向地址与监听本地播放请求。</p>
            </div>
            {@render sectionBadge('media_server')}
          </div>

          {#if sectionError.media_server}
            <div class="banner banner-error">{sectionError.media_server}</div>
          {/if}

          <div class="form-stack">
            <div class="form-row-2">
              <div class="field">
                <label class="field-label" for="ms-host">监听地址（Host）</label>
                <input
                  id="ms-host"
                  type="text"
                  class="input mono"
                  class:is-invalid={Boolean(fieldErrors.media_server?.host)}
                  bind:value={mediaServerDraft.host}
                />
                {#if fieldErrors.media_server?.host}
                  <p class="field-error">{fieldErrors.media_server.host}</p>
                {/if}
              </div>

              <div class="field">
                <label class="field-label" for="ms-port">监听端口（Port）</label>
                <input
                  id="ms-port"
                  type="number"
                  min="1"
                  max="65535"
                  class="input mono"
                  class:is-invalid={Boolean(fieldErrors.media_server?.port)}
                  bind:value={mediaServerDraft.port}
                />
                {#if fieldErrors.media_server?.port}
                  <p class="field-error">{fieldErrors.media_server.port}</p>
                {/if}
              </div>
            </div>

            <div class="field">
              <label class="field-label" for="ms-advertise">对外广播基地址（Advertise Base URL，可选）</label>
              <input
                id="ms-advertise"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.media_server?.advertise_base_url)}
                bind:value={mediaServerDraft.advertise_base_url}
                placeholder={`留空默认使用 http://${mediaServerDraft.host || '0.0.0.0'}:${mediaServerDraft.port || '3100'}`}
              />
              {#if fieldErrors.media_server?.advertise_base_url}
                <p class="field-error">{fieldErrors.media_server.advertise_base_url}</p>
              {:else}
                <p class="field-hint">
                  当前生效地址：<span class="mono">{config.sections.media_server.effective_advertise_base_url}</span>
                </p>
              {/if}
            </div>

            <div class="field">
              <label class="field-label" for="ms-prefix">STRM 路径前缀（STRM Path Prefix）</label>
              <input
                id="ms-prefix"
                type="text"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.media_server?.strm_path_prefix)}
                bind:value={mediaServerDraft.strm_path_prefix}
                placeholder="/d"
              />
              {#if fieldErrors.media_server?.strm_path_prefix}
                <p class="field-error">{fieldErrors.media_server.strm_path_prefix}</p>
              {/if}
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.media_server}
              onclick={() => resetSection('media_server')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.media_server}>
              <Save size={14} />
              <span>{saving.media_server ? '保存中...' : '保存 Media Server 配置'}</span>
            </button>
          </div>
        </form>
      </div>
    {:else if activeTab === 'metadata'}
      <div class="settings-grid">
        <form class="panel settings-card" novalidate onsubmit={submitTmdb}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">TMDB 元数据</h2>
              <p class="card-desc">用于影片/剧集识别、订阅搜索及规范目录命名。</p>
            </div>
            {@render sectionBadge('tmdb')}
          </div>

          {#if sectionError.tmdb}
            <div class="banner banner-error">{sectionError.tmdb}</div>
          {/if}

          <div class="form-stack">
            <SecretField
              id="tmdb-api-key"
              label="TMDB API Key"
              field={tmdbDraft.api_key}
              error={fieldErrors.tmdb?.api_key}
              onchange={(next: SecretFieldState) => (tmdbDraft.api_key = next)}
            />
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.tmdb}
              onclick={() => resetSection('tmdb')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.tmdb}>
              <Save size={14} />
              <span>{saving.tmdb ? '保存中...' : '保存 TMDB 配置'}</span>
            </button>
          </div>
        </form>

        <form class="panel settings-card" novalidate onsubmit={submitOpenai}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">OpenAI 标题解析（可选）</h2>
              <p class="card-desc">正则解析失败时的兜底 LLM 标题提取；留空则仅使用本地规则解析。</p>
            </div>
            {@render sectionBadge('openai')}
          </div>

          {#if sectionError.openai}
            <div class="banner banner-error">{sectionError.openai}</div>
          {/if}

          <div class="form-stack">
            <SecretField
              id="openai-api-key"
              label="API Key"
              field={openaiDraft.api_key}
              error={fieldErrors.openai?.api_key}
              onchange={(next: SecretFieldState) => (openaiDraft.api_key = next)}
            />

            <div class="field">
              <label class="field-label" for="openai-base-url">Base URL（可选）</label>
              <input
                id="openai-base-url"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.openai?.base_url)}
                bind:value={openaiDraft.base_url}
                placeholder="https://api.openai.com/v1"
              />
              {#if fieldErrors.openai?.base_url}
                <p class="field-error">{fieldErrors.openai.base_url}</p>
              {/if}
            </div>

            <div class="field">
              <label class="field-label" for="openai-model">模型名称（Model）</label>
              <input
                id="openai-model"
                type="text"
                class="input mono"
                bind:value={openaiDraft.model}
                placeholder="gpt-4o-mini"
              />
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.openai}
              onclick={() => resetSection('openai')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.openai}>
              <Save size={14} />
              <span>{saving.openai ? '保存中...' : '保存 OpenAI 配置'}</span>
            </button>
          </div>
        </form>

        <form class="panel settings-card" novalidate onsubmit={submitTelegram}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Telegram 机器人</h2>
              <p class="card-desc">接收私聊/频道媒体来源并推送导入结果；Bot Token 留空时保持静默待命。</p>
            </div>
            {@render sectionBadge('telegram')}
          </div>

          {#if sectionError.telegram}
            <div class="banner banner-error">{sectionError.telegram}</div>
          {/if}

          <div class="form-stack">
            <SecretField
              id="telegram-bot-token"
              label="Bot Token"
              field={telegramDraft.bot_token}
              error={fieldErrors.telegram?.bot_token}
              hint="为空时保持静默待命，不轮询也不刷屏重试日志。"
              onchange={(next: SecretFieldState) => (telegramDraft.bot_token = next)}
            />

            <div class="field">
              <label class="field-label" for="telegram-user-id">操作者 User ID（非负整数）</label>
              <input
                id="telegram-user-id"
                type="number"
                min="0"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.telegram?.user_id)}
                bind:value={telegramDraft.user_id}
              />
              {#if fieldErrors.telegram?.user_id}
                <p class="field-error">{fieldErrors.telegram.user_id}</p>
              {/if}
            </div>

            <div class="field">
              <label class="field-label" for="telegram-api-url">自定义 Bot API URL（可选）</label>
              <input
                id="telegram-api-url"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.telegram?.api_url)}
                bind:value={telegramDraft.api_url}
                placeholder="https://api.telegram.org"
              />
              {#if fieldErrors.telegram?.api_url}
                <p class="field-error">{fieldErrors.telegram.api_url}</p>
              {/if}
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.telegram}
              onclick={() => resetSection('telegram')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.telegram}>
              <Save size={14} />
              <span>{saving.telegram ? '保存中...' : '保存 Telegram 配置'}</span>
            </button>
          </div>
        </form>

        <form class="panel settings-card" novalidate onsubmit={submitEmby}>
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Emby 增量通知</h2>
              <p class="card-desc">在本地 `.strm` 或字幕变更后主动通知 Emby 扫描对应媒体路径。</p>
            </div>
            {@render sectionBadge('emby')}
          </div>

          {#if sectionError.emby}
            <div class="banner banner-error">{sectionError.emby}</div>
          {/if}

          <div class="form-stack">
            <label class="toggle-row" for="emby-enable">
              <input id="emby-enable" type="checkbox" bind:checked={embyDraft.enable} />
              <span>启用 Emby 增量更新通知</span>
            </label>

            <div class="field">
              <label class="field-label" for="emby-server-url">Emby 服务地址（Server URL）</label>
              <input
                id="emby-server-url"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.emby?.server_url)}
                bind:value={embyDraft.server_url}
                placeholder="http://127.0.0.1:8096"
              />
              {#if fieldErrors.emby?.server_url}
                <p class="field-error">{fieldErrors.emby.server_url}</p>
              {/if}
            </div>

            <SecretField
              id="emby-api-key"
              label="Emby API Key"
              field={embyDraft.api_key}
              error={fieldErrors.emby?.api_key}
              hint={embyDraft.enable ? '启用通知时必填。' : '未启用时可留空或保留。'}
              onchange={(next: SecretFieldState) => (embyDraft.api_key = next)}
            />

            <div class="form-row-2">
              <div class="field">
                <label class="field-label" for="emby-local-prefix">本机路径前缀（Local Prefix）</label>
                <input
                  id="emby-local-prefix"
                  type="text"
                  class="input mono"
                  bind:value={embyDraft.local_prefix}
                  placeholder="/data/media"
                />
              </div>

              <div class="field">
                <label class="field-label" for="emby-remote-prefix">Emby 路径前缀（Emby Prefix）</label>
                <input
                  id="emby-remote-prefix"
                  type="text"
                  class="input mono"
                  bind:value={embyDraft.emby_prefix}
                  placeholder="/media"
                />
              </div>
            </div>
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.emby}
              onclick={() => resetSection('emby')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.emby}>
              <Save size={14} />
              <span>{saving.emby ? '保存中...' : '保存 Emby 通知配置'}</span>
            </button>
          </div>
        </form>
      </div>
    {:else}
      <div class="settings-grid">
        <form
          class="panel settings-card"
          class:is-restart-pending={isPendingRestart('emby_proxy')}
          novalidate
          onsubmit={submitEmbyProxy}
        >
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Emby 播放代理（Emby Proxy）</h2>
              <p class="card-desc">反代 Emby 并将本地 `.strm` 直链改写为网盘真实下载地址（302 重定向）。</p>
            </div>
            {@render sectionBadge('emby_proxy')}
          </div>

          {#if sectionError.emby_proxy}
            <div class="banner banner-error">{sectionError.emby_proxy}</div>
          {/if}

          <div class="form-stack">
            <label class="toggle-row" for="emby-proxy-enable">
              <input id="emby-proxy-enable" type="checkbox" bind:checked={embyProxyDraft.enable} />
              <span>启用 Emby Proxy HTTP 服务</span>
            </label>

            <div class="form-row-2">
              <div class="field">
                <label class="field-label" for="emby-proxy-host">监听地址（Host）</label>
                <input
                  id="emby-proxy-host"
                  type="text"
                  class="input mono"
                  class:is-invalid={Boolean(fieldErrors.emby_proxy?.host)}
                  bind:value={embyProxyDraft.host}
                />
                {#if fieldErrors.emby_proxy?.host}
                  <p class="field-error">{fieldErrors.emby_proxy.host}</p>
                {/if}
              </div>

              <div class="field">
                <label class="field-label" for="emby-proxy-port">监听端口（Port）</label>
                <input
                  id="emby-proxy-port"
                  type="number"
                  min="1"
                  max="65535"
                  class="input mono"
                  class:is-invalid={Boolean(fieldErrors.emby_proxy?.port)}
                  bind:value={embyProxyDraft.port}
                />
                {#if fieldErrors.emby_proxy?.port}
                  <p class="field-error">{fieldErrors.emby_proxy.port}</p>
                {/if}
              </div>
            </div>

            <div class="field">
              <label class="field-label" for="emby-proxy-upstream">上游 Emby 地址（Upstream Base URL）</label>
              <input
                id="emby-proxy-upstream"
                type="url"
                class="input mono"
                class:is-invalid={Boolean(fieldErrors.emby_proxy?.upstream_base_url)}
                bind:value={embyProxyDraft.upstream_base_url}
                placeholder="http://127.0.0.1:8096"
              />
              {#if fieldErrors.emby_proxy?.upstream_base_url}
                <p class="field-error">{fieldErrors.emby_proxy.upstream_base_url}</p>
              {/if}
            </div>

            <SecretField
              id="emby-proxy-api-key"
              label="Emby API Key（可选）"
              field={embyProxyDraft.api_key}
              error={fieldErrors.emby_proxy?.api_key}
              onchange={(next: SecretFieldState) => (embyProxyDraft.api_key = next)}
            />
          </div>

          <div class="card-actions">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={saving.emby_proxy}
              onclick={() => resetSection('emby_proxy')}
            >
              <RotateCcw size={14} />
              <span>还原</span>
            </button>
            <button type="submit" class="btn btn-primary btn-sm" disabled={saving.emby_proxy}>
              <Save size={14} />
              <span>{saving.emby_proxy ? '保存中...' : '保存 Emby Proxy 配置'}</span>
            </button>
          </div>
        </form>

        <article class="panel settings-card readonly-card">
          <div class="panel-header">
            <div>
              <h2 class="panel-title inline-title">
                <Lock size={15} />
                <span>Web 控制台（Console）</span>
              </h2>
              <p class="card-desc">控制当前 Web 控制台自身的 HTTP 监听参数。</p>
            </div>
            {@render sectionBadge('console')}
          </div>

          <dl class="readonly-grid">
            <div class="readonly-item">
              <dt>启用状态（Enable）</dt>
              <dd class="mono">{config.sections.console.enable ? 'true (已启用)' : 'false'}</dd>
            </div>
            <div class="readonly-item">
              <dt>监听地址（Host）</dt>
              <dd class="mono">{config.sections.console.host}</dd>
            </div>
            <div class="readonly-item">
              <dt>监听端口（Port）</dt>
              <dd class="mono">{config.sections.console.port}</dd>
            </div>
          </dl>

          <div class="readonly-note">
            为避免误关闭控制台或改错端口导致无法访问，Web 端不允许修改 <code>console</code> 配置段。
            如需变更，请直接编辑 <code class="mono">{config.config_path}</code> 并重启服务。
          </div>
        </article>
      </div>
    {/if}
  {/if}
</section>

<style>
  .settings-page {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .banner-content {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .banner-row {
    width: 100%;
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .banner-row > div {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .banner-content span {
    font-size: 12px;
    opacity: 0.9;
  }

  .settings-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(440px, 100%), 1fr));
    gap: 16px;
    align-items: start;
  }

  .settings-card {
    margin-bottom: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .settings-card.is-restart-pending {
    border-color: rgba(245, 158, 11, 0.35);
  }

  .settings-card .panel-header {
    align-items: flex-start;
    margin-bottom: 0;
  }

  .inline-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .card-desc {
    margin: 4px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--color-bb-muted);
  }

  .section-pill {
    flex-shrink: 0;
    font-size: 11px;
    font-weight: 600;
    font-family: var(--font-mono);
    padding: 3px 8px;
    border-radius: 5px;
    border: 1px solid var(--color-bb-line);
    color: var(--color-bb-muted);
    background: rgba(255, 255, 255, 0.04);
  }

  .section-pill.is-live {
    color: #34d399;
    background: rgba(16, 185, 129, 0.12);
    border-color: rgba(16, 185, 129, 0.28);
  }

  .section-pill.is-warn {
    color: #fbbf24;
    background: rgba(245, 158, 11, 0.12);
    border-color: rgba(245, 158, 11, 0.28);
  }

  .section-pill.is-danger {
    color: #fb7185;
    background: rgba(244, 63, 94, 0.12);
    border-color: rgba(244, 63, 94, 0.28);
  }

  .section-pill.is-readonly {
    color: #cbd5e1;
    background: rgba(148, 163, 184, 0.14);
    border-color: rgba(148, 163, 184, 0.3);
  }

  .tab-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #fbbf24;
    box-shadow: 0 0 6px rgba(245, 158, 11, 0.65);
  }

  .form-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .form-row-2 {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .input.is-invalid {
    border-color: rgba(244, 63, 94, 0.65);
  }

  .field-hint {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--color-bb-muted);
  }

  .field-error {
    margin: 2px 0 0;
    font-size: 12px;
    color: #fb7185;
  }

  .toggle-row {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    font-weight: 600;
    color: #ffffff;
    cursor: pointer;
    user-select: none;
  }

  .toggle-row input {
    width: 16px;
    height: 16px;
    accent-color: var(--color-bb-mark);
    cursor: pointer;
  }

  .card-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--color-bb-line);
  }

  .auth-actions {
    flex-wrap: wrap;
  }

  .auth-check-box {
    padding: 10px 12px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-line);
    background: rgba(10, 14, 20, 0.7);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .auth-check-box.is-ok {
    border-color: rgba(16, 185, 129, 0.32);
    background: rgba(16, 185, 129, 0.08);
  }

  .auth-check-box.is-fail {
    border-color: rgba(244, 63, 94, 0.38);
    background: rgba(244, 63, 94, 0.08);
  }

  .auth-check-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12px;
    color: #ffffff;
  }

  .auth-check-header span {
    font-size: 11px;
    color: var(--color-bb-muted);
  }

  .auth-check-msg {
    margin: 0;
    font-size: 12px;
    color: var(--color-bb-ink);
  }

  .auth-check-err {
    margin: 0;
    font-size: 12px;
    color: #fda4af;
    overflow-wrap: anywhere;
  }

  .readonly-card {
    background: rgba(17, 23, 34, 0.72);
  }

  .readonly-grid {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    gap: 12px;
  }

  .readonly-item {
    padding: 10px 12px;
    border: 1px solid var(--color-bb-line);
    border-radius: 6px;
    background: rgba(10, 14, 20, 0.7);
  }

  .readonly-item dt {
    font-size: 11px;
    font-weight: 600;
    color: var(--color-bb-muted);
    margin-bottom: 4px;
  }

  .readonly-item dd {
    margin: 0;
    font-size: 13px;
    color: #ffffff;
  }

  .readonly-note {
    padding: 10px 12px;
    border-radius: 6px;
    border: 1px solid var(--color-bb-line);
    background: rgba(255, 255, 255, 0.03);
    font-size: 12px;
    line-height: 1.55;
    color: var(--color-bb-muted);
  }

  .readonly-note code {
    color: #ffffff;
  }

  .skeleton-stack {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 12px;
  }

  @media (max-width: 768px) {
    .form-row-2 {
      grid-template-columns: 1fr;
    }
  }
</style>
