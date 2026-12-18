<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import Plus from '@lucide/svelte/icons/plus';
  import Search from '@lucide/svelte/icons/search';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Tv from '@lucide/svelte/icons/tv';
  import Film from '@lucide/svelte/icons/film';
  import {
    ApiError,
    listSubscriptions,
    searchCandidates,
    createSubscription,
    deleteSubscription,
    rescanSubscription,
    type SubscriptionItem,
    type CandidateItem,
    type SubscriptionRescanResult,
  } from '../lib/api';
  import { toasts } from '../lib/toast.svelte';
  import { statusLabel } from '../lib/importDisplay';
  import ImportSummaryItems from '../lib/ImportSummaryItems.svelte';
  import Skeleton from '../lib/Skeleton.svelte';
  import ConfirmDialog from '../lib/ui/ConfirmDialog.svelte';
  import ActionMenu from '../lib/ui/ActionMenu.svelte';
  import TextTooltip from '../lib/ui/TextTooltip.svelte';
  import EmptyState from '../lib/ui/EmptyState.svelte';
  import ErrorState from '../lib/ui/ErrorState.svelte';

  type MediaFilter = 'all' | 'movie' | 'tv';
  let items: SubscriptionItem[] = $state([]);
  let loading = $state(false);
  let loadError = $state('');
  let addOpen = $state(false);
  let searchQuery = $state('');
  let searching = $state(false);
  let candidates: CandidateItem[] = $state([]);
  let searchError = $state('');
  let addError = $state('');
  let hasSearched = $state(false);
  let mediaFilter: MediaFilter = $state('all');
  let addingKey = $state<string | null>(null);

  let rescanningId = $state<number | null>(null);
  let rescanResult: SubscriptionRescanResult | null = $state(null);
  let rescanError = $state('');

  let deleteTarget = $state<SubscriptionItem | null>(null);
  let deletingId = $state<number | null>(null);

  const visibleCandidates = $derived(
    mediaFilter === 'all' ? candidates : candidates.filter((c) => c.media_type === mediaFilter),
  );

  async function load() {
    loading = true;
    loadError = '';
    try {
      const resp = await listSubscriptions();
      items = resp.items;
    } catch (err) {
      const msg = err instanceof ApiError ? `加载订阅失败: ${err.body}` : String(err);
      loadError = msg;
      toasts.error(msg);
    } finally {
      loading = false;
    }
  }

  function openAdd() {
    closeRescan();
    addOpen = true;
    addError = '';
  }

  function closeAdd() {
    addOpen = false;
    addError = '';
  }

  async function doSearch() {
    const q = searchQuery.trim();
    if (!q) return;
    searching = true;
    searchError = '';
    addError = '';
    hasSearched = true;
    try {
      const resp = await searchCandidates(q);
      candidates = resp.candidates;
    } catch (err) {
      searchError = err instanceof ApiError ? `搜索失败: ${err.body}` : String(err);
      candidates = [];
    } finally {
      searching = false;
    }
  }

  function candidateKey(c: CandidateItem): string {
    return `${c.media_type}:${c.tmdb_id}`;
  }

  async function addCandidate(c: CandidateItem) {
    addingKey = candidateKey(c);
    addError = '';
    try {
      await createSubscription({
        tmdb_id: c.tmdb_id,
        media_type: c.media_type,
        title_zh: c.title || c.original_title || undefined,
        title_en: c.original_title && c.original_title !== c.title ? c.original_title : undefined,
        year: c.year ?? undefined,
        poster_path: c.poster_path ?? undefined,
        overview: c.overview ?? undefined,
      });
      toasts.success(`成功订阅「${c.title || c.original_title}」`);
      await load();
    } catch (err) {
      const msg = err instanceof ApiError ? `添加失败: ${err.body}` : String(err);
      addError = msg;
      toasts.error(msg);
    } finally {
      addingKey = null;
    }
  }

  function isAlreadySubscribed(c: CandidateItem): boolean {
    return items.some((s) => s.tmdb_id === c.tmdb_id && s.media_type === c.media_type);
  }

  async function confirmDelete() {
    const target = deleteTarget;
    if (!target || deletingId != null) return;
    deletingId = target.id;
    const title = displayTitle(target);
    try {
      await deleteSubscription(target.id);
      deleteTarget = null;
      toasts.success(`已删除订阅「${title}」`);
      await load();
    } catch (err) {
      const msg = err instanceof ApiError ? `删除失败: ${err.body}` : String(err);
      toasts.error(msg);
    } finally {
      deletingId = null;
    }
  }

  async function doRescan(item: SubscriptionItem) {
    addOpen = false;
    rescanningId = item.id;
    rescanResult = null;
    rescanError = '';
    const title = displayTitle(item);
    toasts.info(`已下发「${title}」重扫任务`);
    try {
      const result = await rescanSubscription(item.id);
      rescanResult = result;
      if (result.status === 'failed') {
        toasts.error(`「${title}」重扫失败${result.error ? `: ${result.error}` : ''}`);
      } else if (result.status === 'partially_failed') {
        toasts.warning(`「${title}」重扫完成，部分失败`);
      } else if (result.summary) {
        toasts.success(`「${title}」重扫完成`);
      } else {
        toasts.info(`「${title}」重扫完成，未发现新文件`);
      }
    } catch (err) {
      rescanError = err instanceof ApiError ? `重扫失败: ${err.body}` : String(err);
      toasts.error(rescanError);
    } finally {
      rescanningId = null;
    }
  }

  function closeRescan() {
    rescanResult = null;
    rescanError = '';
  }

  function mediaTypeLabel(mt: string): string {
    return mt === 'movie' ? '电影' : mt === 'tv' ? '剧集' : mt;
  }

  function displayTitle(item: SubscriptionItem): string {
    return item.title_zh || item.title_en || `TMDB #${item.tmdb_id}`;
  }

  function originalTitle(item: SubscriptionItem): string | null {
    const primary = displayTitle(item);
    const other = item.title_zh === primary ? item.title_en : item.title_zh;
    return other && other !== primary ? other : null;
  }

  function formatDate(value: string | null | undefined): string {
    if (!value) return '';
    const d = new Date(value);
    return Number.isNaN(d.getTime()) ? value : d.toLocaleDateString();
  }

  function posterUrl(
    path: string | null | undefined,
    size: 'w92' | 'w185' | 'w300' = 'w300',
  ): string | null {
    if (!path) return null;
    return `https://image.tmdb.org/t/p/${size}${path}`;
  }

  function tmdbUrl(mediaType: string, id: number): string {
    const kind = mediaType === 'tv' ? 'tv' : 'movie';
    return `https://www.themoviedb.org/${kind}/${id}`;
  }

  function titleWithYear(title: string, year: string | null | undefined): string {
    return year ? `${title} (${year})` : title;
  }

  $effect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (addOpen) closeAdd();
        if (rescanResult || rescanError) closeRescan();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  load();
</script>

<section>
  <header class="page-header">
    <div>
      <h1 class="page-title">
        订阅管理
        {#if items.length > 0}
          <span class="page-count">{items.length} 个目标</span>
        {/if}
      </h1>
    </div>
    <div class="page-actions">
      <button type="button" class="btn btn-primary" onclick={openAdd}>
        <Plus size={15} />
        <span>添加订阅</span>
      </button>
    </div>
  </header>

  {#if loading}
    <div class="poster-grid">
      {#each Array(6) as _, i (i)}
        <div class="poster-card">
          <div class="poster-wrap">
            <Skeleton height="100%" width="100%" rounded="0" />
          </div>
          <div class="poster-meta">
            <Skeleton height="14px" width="45%" />
            <Skeleton height="18px" width="75%" />
            <Skeleton height="12px" width="95%" />
            <Skeleton height="12px" width="80%" />
            <div class="poster-actions">
              <Skeleton height="30px" width="100%" rounded="6px" />
            </div>
          </div>
        </div>
      {/each}
    </div>
  {:else if loadError}
    <ErrorState
      title="订阅列表加载失败"
      message={loadError}
      retrying={loading}
      onRetry={load}
    />
  {:else if items.length === 0}
    <EmptyState
      icon={Tv}
      title="还没有订阅目标"
      description="添加 TMDB 电影或剧集后，频道新到的资源会按订阅自动过滤并导入；网盘中已有的资源可通过「立即重扫」手动查找。"
      actionLabel="添加第一个订阅"
      onAction={openAdd}
    />
  {:else}
    <div class="poster-grid">
      {#each items as item (item.id)}
        {@const fullTitle = titleWithYear(displayTitle(item), item.year)}
        {@const origTitle = originalTitle(item)}
        <article class="poster-card">
          <div class="poster-wrap">
            {#if posterUrl(item.poster_path, 'w300')}
              <img
                class="poster-img"
                src={posterUrl(item.poster_path, 'w300')}
                alt={displayTitle(item)}
                loading="lazy"
              />
            {:else}
              <div class="media-poster-fallback" style="height: 100%; font-size: 13px;">
                {mediaTypeLabel(item.media_type)}
              </div>
            {/if}
          </div>

          <div class="poster-meta">
            <div class="poster-kicker">
              <span
                class="poster-badge is-static"
                class:badge-tv={item.media_type === 'tv'}
                class:badge-movie={item.media_type === 'movie'}
              >
                {mediaTypeLabel(item.media_type)}
              </span>
              <a
                class="media-tmdb"
                href={tmdbUrl(item.media_type, item.tmdb_id)}
                target="_blank"
                rel="noreferrer"
                title="前往 TMDB 页面"
              >
                #{item.tmdb_id}
              </a>
              {#if formatDate(item.create_time)}
                <span class="media-time">{formatDate(item.create_time)}</span>
              {/if}
            </div>

            <TextTooltip text={fullTitle} class="poster-title">
              <span class="truncate-1">{fullTitle}</span>
            </TextTooltip>

            {#if origTitle}
              <TextTooltip text={origTitle} class="poster-sub-title">
                <span class="truncate-1">{origTitle}</span>
              </TextTooltip>
            {/if}

            {#if item.overview}
              <TextTooltip text={item.overview} class="media-overview">
                <span>{item.overview}</span>
              </TextTooltip>
            {/if}

            <div class="poster-actions">
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                style="flex: 1;"
                disabled={rescanningId === item.id || deletingId != null}
                onclick={() => doRescan(item)}
              >
                <RefreshCw size={13} class={rescanningId === item.id ? 'animate-spin' : ''} />
                <span>{rescanningId === item.id ? '重扫中…' : '立即重扫'}</span>
              </button>
              <ActionMenu
                label={`${displayTitle(item)} 更多操作`}
                disabled={deletingId != null}
                items={[
                  {
                    id: 'tmdb',
                    label: '查看 TMDB 页面',
                    icon: ExternalLink,
                    href: tmdbUrl(item.media_type, item.tmdb_id),
                    external: true,
                  },
                  {
                    id: 'delete',
                    label: '删除订阅',
                    icon: Trash2,
                    tone: 'danger',
                    onSelect: () => {
                      deleteTarget = item;
                    },
                  },
                ]}
              />
            </div>
          </div>
        </article>
      {/each}
    </div>
  {/if}

  <ConfirmDialog
    open={deleteTarget != null}
    title="确认删除订阅"
    description={deleteTarget
      ? `确定要删除订阅「${titleWithYear(displayTitle(deleteTarget), deleteTarget.year)}」吗？删除后频道新到的资源将不再按该目标过滤导入，不会删除已入库的本地文件。`
      : ''}
    confirmLabel={deletingId != null ? '删除中…' : '确认删除'}
    loading={deletingId != null}
    onConfirm={confirmDelete}
    onCancel={() => {
      deleteTarget = null;
    }}
  />

  <!-- Add Drawer -->
  {#if addOpen}
    <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
    <div class="drawer-backdrop" onclick={closeAdd} role="presentation"></div>
    <aside class="drawer drawer-wide">
      <header class="drawer-header">
        <h2 class="drawer-title">添加订阅</h2>
        <button type="button" onclick={closeAdd} class="drawer-close" aria-label="关闭">
          <X size={16} />
        </button>
      </header>

      <div class="drawer-body">
        <form
          class="drawer-search"
          onsubmit={(e) => {
            e.preventDefault();
            doSearch();
          }}
        >
          <div class="search-wrap">
            <Search class="search-icon" size={16} />
            <input
              type="text"
              bind:value={searchQuery}
              placeholder="输入电影或剧集名称…"
              class="input"
            />
          </div>
          <button type="submit" class="btn btn-primary" disabled={searching || !searchQuery.trim()}>
            {searching ? '搜索中…' : '搜索'}
          </button>
        </form>

        <div class="seg" role="group" aria-label="类型筛选">
          <button
            type="button"
            class="seg-btn"
            class:is-active={mediaFilter === 'all'}
            onclick={() => {
              mediaFilter = 'all';
            }}
          >
            全部
          </button>
          <button
            type="button"
            class="seg-btn"
            class:is-active={mediaFilter === 'movie'}
            onclick={() => {
              mediaFilter = 'movie';
            }}
          >
            电影
          </button>
          <button
            type="button"
            class="seg-btn"
            class:is-active={mediaFilter === 'tv'}
            onclick={() => {
              mediaFilter = 'tv';
            }}
          >
            剧集
          </button>
        </div>

        {#if searchError}
          <ErrorState
            compact
            title="搜索失败"
            message={searchError}
            retrying={searching}
            onRetry={doSearch}
          />
        {:else if addError}
          <div class="banner banner-error">{addError}</div>
        {/if}

        {#if searching}
          <div class="detail-grid">
            {#each Array(4) as _, i (i)}
              <div style="display: flex; gap: 14px; padding: 12px 0; border-bottom: 1px solid var(--color-bb-line);">
                <Skeleton width="58px" height="87px" rounded="5px" />
                <div style="flex: 1; display: flex; flex-direction: column; gap: 8px;">
                  <Skeleton width="35%" height="14px" />
                  <Skeleton width="65%" height="16px" />
                  <Skeleton width="95%" height="12px" />
                  <Skeleton width="80%" height="12px" />
                </div>
              </div>
            {/each}
          </div>
        {:else if visibleCandidates.length > 0}
          <div class="media-list media-list-plain">
            {#each visibleCandidates as c (candidateKey(c))}
              {@const subscribed = isAlreadySubscribed(c)}
              <article class="media-row">
                {#if posterUrl(c.poster_path, 'w185')}
                  <img
                    class="media-poster media-poster-lg"
                    src={posterUrl(c.poster_path, 'w185')}
                    alt=""
                    width="58"
                    height="87"
                  />
                {:else}
                  <div class="media-poster media-poster-lg media-poster-fallback">
                    {mediaTypeLabel(c.media_type)}
                  </div>
                {/if}
                <div class="media-body">
                  <div class="media-kicker">
                    <span
                      class="poster-badge is-static"
                      class:badge-tv={c.media_type === 'tv'}
                      class:badge-movie={c.media_type === 'movie'}
                    >
                      {mediaTypeLabel(c.media_type)}
                    </span>
                    <a
                      class="media-tmdb"
                      href={tmdbUrl(c.media_type, c.tmdb_id)}
                      target="_blank"
                      rel="noreferrer"
                    >
                      TMDB {c.tmdb_id}
                    </a>
                  </div>
                  <div class="cell-title">{titleWithYear(c.title, c.year)}</div>
                  {#if c.original_title && c.original_title !== c.title}
                    <div class="cell-sub">{c.original_title}</div>
                  {/if}
                  {#if c.overview}
                    <p class="media-overview">{c.overview}</p>
                  {/if}
                </div>
                <div class="row-actions">
                  <button
                    type="button"
                    class="btn btn-sm"
                    class:btn-primary={!subscribed && addingKey !== candidateKey(c)}
                    class:btn-ghost={subscribed || addingKey === candidateKey(c)}
                    disabled={addingKey === candidateKey(c) || subscribed}
                    onclick={() => addCandidate(c)}
                  >
                    {#if subscribed}
                      已订阅
                    {:else if addingKey === candidateKey(c)}
                      添加中…
                    {:else}
                      + 订阅
                    {/if}
                  </button>
                </div>
              </article>
            {/each}
          </div>
        {:else if !searchError && hasSearched}
          <EmptyState
            compact
            icon={Film}
            title="没有匹配的 TMDB 结果"
            description="尝试更换中文片名、英文原名或检查类型筛选条件。"
          />
        {:else if !searchError}
          <EmptyState
            compact
            icon={Search}
            title="搜索 TMDB 影视目标"
            description="输入电影或剧集名称，从候选中选择并加入自动订阅。"
          />
        {/if}
      </div>
    </aside>
  {/if}

  <!-- Rescan Results Drawer -->
  {#if rescanResult || rescanError}
    <!-- svelte-ignore a11y_no_static_element_interactions a11y_click_events_have_key_events -->
    <div class="drawer-backdrop" onclick={closeRescan} role="presentation"></div>
    <aside class="drawer">
      <header class="drawer-header">
        <h2 class="drawer-title">重扫结果</h2>
        <button type="button" onclick={closeRescan} class="drawer-close" aria-label="关闭">
          <X size={16} />
        </button>
      </header>

      <div class="drawer-body">
        {#if rescanError}
          <ErrorState compact title="重扫失败" message={rescanError} />
        {:else if rescanResult}
          {#if rescanResult.summary}
            <div class="import-summary" data-status={rescanResult.status}>
              <div class="result-row">
                <span class="status status-{rescanResult.status}">
                  <span class="pulse-dot"></span>
                  {statusLabel(rescanResult.status)}
                </span>
                {#if rescanResult.title}
                  <span class="cell-title"
                    >{rescanResult.title}{rescanResult.year ? ` (${rescanResult.year})` : ''}</span
                  >
                {/if}
              </div>
              <ImportSummaryItems summary={rescanResult.summary} />
            </div>
          {:else if rescanResult.status === 'failed'}
            <ErrorState
              compact
              title="重扫执行失败"
              message={rescanResult.error || '重扫失败'}
            />
          {:else}
            <EmptyState
              compact
              icon={RefreshCw}
              title="未发现匹配的新文件"
              description="当前网盘与索引源中暂无可导入的新增资源。"
            />
          {/if}
        {/if}
      </div>
    </aside>
  {/if}
</section>
