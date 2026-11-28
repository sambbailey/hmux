export type Shortcut = { kind: 'workspace' | 'agent'; index: number } | { kind: 'settings' };

type KeyLike = Pick<KeyboardEvent, 'code' | 'metaKey' | 'altKey' | 'ctrlKey' | 'shiftKey'>;

/** ⌘1-9 -> workspace N-1; ⌥⌘1-9 -> agent N-1; ⌘, -> settings; anything else null. */
export function matchShortcut(e: KeyLike): Shortcut | null {
  if (!e.metaKey || e.ctrlKey || e.shiftKey) return null;
  if (e.code === 'Comma') return e.altKey ? null : { kind: 'settings' };
  const m = /^Digit([1-9])$/.exec(e.code);
  if (!m) return null;
  const index = Number(m[1]) - 1;
  return { kind: e.altKey ? 'agent' : 'workspace', index };
}
