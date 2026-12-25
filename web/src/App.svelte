<script lang="ts">
  import { Router, Route, Link } from 'svelte-routing';
  import { Tooltip } from 'bits-ui';
  import Inbox from '@lucide/svelte/icons/inbox';
  import Search from '@lucide/svelte/icons/search';
  import FolderTree from '@lucide/svelte/icons/folder-tree';
  import ListPlus from '@lucide/svelte/icons/list-plus';
  import Settings from '@lucide/svelte/icons/settings';
  import Sun from '@lucide/svelte/icons/sun';
  import Moon from '@lucide/svelte/icons/moon';
  import LazyRoute from './lib/LazyRoute.svelte';
  import ToastContainer from './lib/ToastContainer.svelte';
  import ShareImportDialog from './lib/ShareImportDialog.svelte';
  import { theme } from './lib/theme.svelte';

  const loadSubscriptionsPage = () => import('./routes/SubscriptionsPage.svelte');
  const loadImportsPage = () => import('./routes/ImportsPage.svelte');
  const loadFilesPage = () => import('./routes/FilesPage.svelte');
  const loadMediaDirsPage = () => import('./routes/MediaDirsPage.svelte');
  const loadSettingsPage = () => import('./routes/SettingsPage.svelte');

  let { url = '' }: { url?: string } = $props();
</script>

<Tooltip.Provider>
  <div class="shell">
    <ToastContainer />
    <Router {url}>
      <header class="header">
        <div class="header-inner">
          <nav class="nav">
            <Link to="/subscriptions" class="brand">
              <div class="logo-badge">B</div>
              <span class="logo-text">BigBrother</span>
            </Link>
            <div class="nav-links">
              <Link
                to="/subscriptions"
                getProps={({ location }) => ({
                  class:
                    location.pathname === '/' || location.pathname.startsWith('/subscriptions')
                      ? 'nav-link is-active'
                      : 'nav-link',
                })}
              >
                <ListPlus size={15} />
                <span>订阅管理</span>
              </Link>
              <Link
                to="/imports"
                getProps={({ location }) => ({
                  class: location.pathname.startsWith('/imports')
                    ? 'nav-link is-active'
                    : 'nav-link',
                })}
              >
                <Inbox size={15} />
                <span>导入历史</span>
              </Link>
              <Link
                to="/files"
                getProps={({ location }) => ({
                  class: location.pathname.startsWith('/files')
                    ? 'nav-link is-active'
                    : 'nav-link',
                })}
              >
                <Search size={15} />
                <span>搜索中心</span>
              </Link>
              <Link
                to="/media"
                getProps={({ location }) => ({
                  class: location.pathname.startsWith('/media')
                    ? 'nav-link is-active'
                    : 'nav-link',
                })}
              >
                <FolderTree size={15} />
                <span>媒体库</span>
              </Link>
              <Link
                to="/settings"
                getProps={({ location }) => ({
                  class: location.pathname.startsWith('/settings')
                    ? 'nav-link is-active'
                    : 'nav-link',
                })}
              >
                <Settings size={15} />
                <span>系统设置</span>
              </Link>
            </div>
            <div class="header-right">
              <button
                type="button"
                class="btn btn-ghost btn-sm theme-toggle"
                onclick={() => theme.toggle()}
                aria-label={theme.isDark ? '切换到浅色模式' : '切换到暗色模式'}
                title={theme.isDark ? '切换到浅色模式' : '切换到暗色模式'}
              >
                {#if theme.isDark}
                  <Sun size={15} />
                {:else}
                  <Moon size={15} />
                {/if}
              </button>
              <ShareImportDialog />
            </div>
          </nav>
        </div>
      </header>

      <main class="main">
        <Route path="/subscriptions"><LazyRoute loader={loadSubscriptionsPage} /></Route>
        <Route path="/imports/*"><LazyRoute loader={loadImportsPage} /></Route>
        <Route path="/files"><LazyRoute loader={loadFilesPage} /></Route>
        <Route path="/media"><LazyRoute loader={loadMediaDirsPage} /></Route>
        <Route path="/settings"><LazyRoute loader={loadSettingsPage} /></Route>
        <Route path="/"><LazyRoute loader={loadSubscriptionsPage} /></Route>
      </main>
    </Router>
  </div>
</Tooltip.Provider>

<style>
  .shell {
    min-height: 100vh;
    background: var(--color-bb-paper);
    color: var(--color-bb-ink);
    font-family: var(--font-sans);
    display: flex;
    flex-direction: column;
  }

  .header {
    position: sticky;
    top: 0;
    z-index: 40;
    background: var(--color-bb-header-bg);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid var(--color-bb-line);
  }

  .header-inner {
    max-width: 1280px;
    margin: 0 auto;
    padding: 0 24px;
  }

  .nav {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 58px;
  }

  :global(.brand) {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    text-decoration: none;
    flex-shrink: 0;
  }

  .logo-badge {
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: var(--color-bb-mark);
    display: flex;
    align-items: center;
    justify-content: center;
    color: #ffffff;
    font-size: 14px;
    font-weight: 800;
  }

  .logo-text {
    font-size: 15px;
    font-weight: 700;
    color: var(--color-bb-ink-strong);
    letter-spacing: -0.02em;
  }

  .nav-links {
    display: flex;
    align-items: center;
    gap: 3px;
    background: var(--color-bb-surface-subtle);
    padding: 3px;
    border-radius: 8px;
    border: 1px solid var(--color-bb-line);
  }

  :global(.nav-link) {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 13px;
    border-radius: 6px;
    border: 1px solid transparent;
    font-size: 13px;
    font-weight: 600;
    color: var(--color-bb-muted);
    text-decoration: none;
    transition: all 0.15s ease;
  }

  :global(.nav-link):hover {
    color: var(--color-bb-ink-strong);
  }

  :global(.nav-link.is-active) {
    color: var(--color-bb-ink-strong);
    background: var(--color-bb-surface);
    border-color: var(--color-bb-line);
  }

  .header-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .theme-toggle {
    width: 32px;
    padding: 0;
  }

  .main {
    max-width: 1280px;
    width: 100%;
    margin: 0 auto;
    padding: 28px 24px 64px;
    flex: 1;
  }

  @media (max-width: 768px) {
    .header-inner {
      padding: 0 16px;
    }

    .main {
      padding: 20px 16px 48px;
    }

    .nav {
      flex-direction: column;
      align-items: stretch;
      gap: 10px;
      padding: 12px 0;
      min-height: auto;
    }

    .header-right {
      justify-content: flex-end;
    }

    .nav-links {
      overflow-x: auto;
      justify-content: flex-start;
      scrollbar-width: none;
    }

    .nav-links::-webkit-scrollbar {
      display: none;
    }

    :global(.nav-link) {
      white-space: nowrap;
      flex-shrink: 0;
    }
  }
</style>
