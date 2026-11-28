export interface Shortcut {
  kind: 'workspace' | 'agent';
  index: number;
}

type KeyLike = Pick<KeyboardEvent, 'code' | 'metaKey' | 'altKey' | 'ctrlKey' | 'shiftKey'>;

/** ⌘1-9 -> workspace N-1; ⌥⌘1-9 -> agent N-1; anything else null. */
export function matchShortcut(e: KeyLike): Shortcut | null {
  const m = /^Digit([1-9])$/.exec(e.code);
  if (!m || !e.metaKey || e.ctrlKey || e.shiftKey) return null;
  const index = Number(m[1]) - 1;
  return { kind: e.altKey ? 'agent' : 'workspace', index };
}
