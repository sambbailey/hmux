import { signal } from '@angular/core';

/** What the UI actually renders: `<html data-theme>`, terminals, CSS. Never `system`. */
export type ResolvedTheme =
  | 'dark' | 'light' | 'nord' | 'tokyo-night' | 'mocha' | 'gruvbox' | 'rose-pine'
  | 'kanagawa-wave' | 'kanagawa-dragon' | 'everforest' | 'github-dimmed' | 'gruvbox-material' | 'cutie-pro' | 'latte' | 'solarized-light';
/** What the user picks in Settings → Appearance. `system` follows macOS via the pair. */
export type ThemeId = 'system' | ResolvedTheme;
export type ThemeKind = 'auto' | 'dark' | 'light';

/** Picker order. Ids and kinds match the backend (`hmux-core` `settings.rs` `THEMES`). */
export const THEMES: readonly { id: ThemeId; label: string; kind: ThemeKind }[] = [
  { id: 'system', label: 'System', kind: 'auto' },
  { id: 'dark', label: 'Dark', kind: 'dark' },
  { id: 'light', label: 'Light', kind: 'light' },
  { id: 'nord', label: 'Nord', kind: 'dark' },
  { id: 'tokyo-night', label: 'Tokyo Night', kind: 'dark' },
  { id: 'mocha', label: 'Catppuccin Mocha', kind: 'dark' },
  { id: 'gruvbox', label: 'Gruvbox', kind: 'dark' },
  { id: 'rose-pine', label: 'Rosé Pine', kind: 'dark' },
  { id: 'kanagawa-wave', label: 'Kanagawa Wave', kind: 'dark' },
  { id: 'kanagawa-dragon', label: 'Kanagawa Dragon', kind: 'dark' },
  { id: 'everforest', label: 'Everforest', kind: 'dark' },
  { id: 'github-dimmed', label: 'GitHub Dark Dimmed', kind: 'dark' },
  { id: 'gruvbox-material', label: 'Gruvbox Material', kind: 'dark' },
  { id: 'cutie-pro', label: 'Cutie Pro', kind: 'dark' },
  { id: 'latte', label: 'Catppuccin Latte', kind: 'light' },
  { id: 'solarized-light', label: 'Solarized Light', kind: 'light' },
];

/** The dark and light themes `system` switches between (settings `themeDark` / `themeLight`). */
export interface ThemePair {
  dark: ResolvedTheme;
  light: ResolvedTheme;
}
export const DEFAULT_PAIR: ThemePair = { dark: 'dark', light: 'light' };

/** Where the saved setting is mirrored so `main.ts` can apply it before Angular boots. */
export const THEME_STORAGE_KEY = 'hmux.theme';
export const THEME_PAIR_STORAGE_KEY = 'hmux.themePair';

/** `v` is a built-in theme of `kind` (for System's pair). */
export function isThemeOfKind(v: unknown, kind: 'dark' | 'light'): v is ResolvedTheme {
  return THEMES.some((t) => t.id === v && t.kind === kind);
}

const DARK_QUERY = '(prefers-color-scheme: dark)';

export function isTheme(v: unknown): v is ThemeId {
  return THEMES.some((t) => t.id === v);
}

/** The mirrored setting; missing, junk or unreadable storage gives `dark`. */
export function readStoredTheme(st: Pick<Storage, 'getItem'> = localStorage): ThemeId {
  try {
    const v = st.getItem(THEME_STORAGE_KEY);
    return isTheme(v) ? v : 'dark';
  } catch {
    return 'dark';
  }
}

/** `system` → the pair's dark or light theme by the OS appearance; others unchanged. */
export function resolveTheme(t: ThemeId, systemDark: boolean, pair: ThemePair = DEFAULT_PAIR): ResolvedTheme {
  return t === 'system' ? (systemDark ? pair.dark : pair.light) : t;
}

/** The mirrored System pair; a missing, junk or wrong-kind side falls back alone. */
export function readStoredPair(st: Pick<Storage, 'getItem'> = localStorage): ThemePair {
  let v: { dark?: unknown; light?: unknown } = {};
  try {
    const parsed: unknown = JSON.parse(st.getItem(THEME_PAIR_STORAGE_KEY) ?? '{}');
    if (parsed && typeof parsed === 'object') v = parsed;
  } catch {
    /* junk or unreadable: defaults */
  }
  return {
    dark: isThemeOfKind(v.dark, 'dark') ? v.dark : DEFAULT_PAIR.dark,
    light: isThemeOfKind(v.light, 'light') ? v.light : DEFAULT_PAIR.light,
  };
}

/** Mirror the System pair for the next launch. Errors are ignored. */
export function mirrorPair(p: ThemePair, st: Pick<Storage, 'setItem'> = localStorage): void {
  try {
    st.setItem(THEME_PAIR_STORAGE_KEY, JSON.stringify({ dark: p.dark, light: p.light }));
  } catch {
    /* storage unavailable: the next launch uses the default pair */
  }
}

/** The OS prefers dark (dark when matchMedia is unavailable). */
export function systemPrefersDark(mm: (q: string) => { matches: boolean } = (q) => matchMedia(q)): boolean {
  try {
    return mm(DARK_QUERY).matches;
  } catch {
    return true;
  }
}

/** Subscribe to OS appearance changes; returns the unsubscribe. */
export function watchSystemDark(cb: (dark: boolean) => void): () => void {
  try {
    const mq = matchMedia(DARK_QUERY);
    const on = (e: { matches: boolean }) => cb(e.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  } catch {
    return () => {};
  }
}

const light = signal(false);
/** A light theme is showing (for pictures that come in two versions; CSS uses the tokens). */
export const lightTheme = light.asReadonly();

/** Set `<html data-theme>` to a resolved theme. */
export function applyTheme(resolved: ResolvedTheme, root: HTMLElement = document.documentElement): void {
  root.dataset['theme'] = resolved;
  light.set(isThemeOfKind(resolved, 'light'));
}

/** Mirror the saved setting (including `system`) for the next launch. Errors are ignored. */
export function mirrorTheme(t: ThemeId, st: Pick<Storage, 'setItem'> = localStorage): void {
  try {
    st.setItem(THEME_STORAGE_KEY, t);
  } catch {
    /* storage unavailable: the next launch starts Dark */
  }
}
