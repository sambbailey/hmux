/** What the user picks in Settings → Appearance. `system` follows macOS. */
export type ThemeId = 'system' | 'dark' | 'light' | 'nord';
/** What the UI actually renders: `<html data-theme>`, terminals, CSS. Never `system`. */
export type ResolvedTheme = 'dark' | 'light' | 'nord';

/** Picker order. Ids match the backend (`hmux-core` `settings.rs` `THEMES`). */
export const THEMES: readonly { id: ThemeId; label: string }[] = [
  { id: 'system', label: 'System' },
  { id: 'dark', label: 'Dark' },
  { id: 'light', label: 'Light' },
  { id: 'nord', label: 'Nord' },
];

/** Where the saved setting is mirrored so `main.ts` can apply it before Angular boots. */
export const THEME_STORAGE_KEY = 'hmux.theme';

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

/** `system` → dark or light by the OS appearance (never Nord); others unchanged. */
export function resolveTheme(t: ThemeId, systemDark: boolean): ResolvedTheme {
  return t === 'system' ? (systemDark ? 'dark' : 'light') : t;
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

/** Set `<html data-theme>` to a resolved theme. */
export function applyTheme(resolved: ResolvedTheme, root: HTMLElement = document.documentElement): void {
  root.dataset['theme'] = resolved;
}

/** Mirror the saved setting (including `system`) for the next launch. Errors are ignored. */
export function mirrorTheme(t: ThemeId, st: Pick<Storage, 'setItem'> = localStorage): void {
  try {
    st.setItem(THEME_STORAGE_KEY, t);
  } catch {
    /* storage unavailable: the next launch starts Dark */
  }
}
