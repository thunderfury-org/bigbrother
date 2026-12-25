const STORAGE_KEY = 'bb-theme';

export type ThemeMode = 'light' | 'dark';

function readInitialTheme(): ThemeMode {
  if (typeof window === 'undefined') return 'light';
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved === 'dark' || saved === 'light') {
      return saved;
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return 'light';
}

function applyThemeToDocument(mode: ThemeMode) {
  if (typeof document === 'undefined') return;
  document.documentElement.dataset.theme = mode;
  document.documentElement.style.colorScheme = mode;
}

function createThemeStore() {
  const initial = readInitialTheme();
  let mode = $state<ThemeMode>(initial);

  applyThemeToDocument(initial);

  return {
    get mode(): ThemeMode {
      return mode;
    },
    get isDark(): boolean {
      return mode === 'dark';
    },
    set(next: ThemeMode) {
      mode = next;
      applyThemeToDocument(next);
      try {
        window.localStorage.setItem(STORAGE_KEY, next);
      } catch {
        // Ignore storage errors.
      }
    },
    toggle() {
      this.set(mode === 'light' ? 'dark' : 'light');
    },
  };
}

export const theme = createThemeStore();
