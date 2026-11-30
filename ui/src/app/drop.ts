/** Files dropped on the window (Tauri reports paths, not File objects). */
export interface FileDropEvent {
  type: 'enter' | 'over' | 'drop' | 'leave';
  paths: string[];
}

/** Characters a shell would read specially in a word. */
const SHELL_SPECIAL = /[^A-Za-z0-9_\-.,:/@%+=~^]/g;

/**
 * Paths as a terminal gets them from a Finder drop (like Terminal.app):
 * each backslash-escaped, space-separated, with a trailing space.
 */
export function shellPaths(paths: string[]): string {
  return paths.map((p) => p.replace(SHELL_SPECIAL, (c) => `\\${c}`) + ' ').join('');
}

/** Paths for a chat message: quoted only when they contain whitespace. */
export function chatPaths(paths: string[]): string {
  return paths.map((p) => (/\s/.test(p) ? `"${p}"` : p)).join(' ');
}
