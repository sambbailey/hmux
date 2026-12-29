import type { NewAgentKind } from './api.service';

export type Shortcut =
  | { kind: 'workspace' | 'agent'; index: number }
  | { kind: 'settings' }
  | { kind: 'palette' }
  | { kind: 'board' }
  | { kind: 'overview' }
  | { kind: 'git' }
  | { kind: 'files' }
  | { kind: 'find' }
  | { kind: 'sidebar' }
  | { kind: 'gitPane' }
  | { kind: 'restart' }
  | { kind: 'close' }
  | { kind: 'jump' }
  | { kind: 'openInWorkspace' }
  | { kind: 'teammate'; dir: 1 | -1 }
  | { kind: 'new'; agent: NewAgentKind };

type KeyLike = Pick<KeyboardEvent, 'code' | 'metaKey' | 'altKey' | 'ctrlKey' | 'shiftKey'>;

/**
 * ⌘1-9 -> tab N-1 as drawn (agent or ticket) in the current workspace; ⌥⌘1-9 -> workspace N-1; ⌥⌘0 -> Overview; ⌘, -> settings;
 * ⌘K -> command palette; ⌘J -> the agent or ticket of the newest alert; ⌘B -> ticket board; ⌘G -> Git view; ⌘E -> Files view; ⌘F -> find in the focused pane; ⌘\ -> collapse/expand the agent sidebar; ⇧⌘G -> Git side pane; ⌘R -> restart the selected agent; ⌥⌘←/→ -> previous/next teammate; ⌘T -> new Claude (chat) tab; ⌥⌘C -> new Codex tab; ⌥⌘G -> new Grok Build tab; ⌘W -> close (remove) the selected agent; ⌘O -> from Overview to the open agent's workspace; ⇧⌘T -> new Terminal; anything else null.
 */
export function matchShortcut(e: KeyLike): Shortcut | null {
  if (!e.metaKey || e.ctrlKey) return null;
  if (e.code === 'KeyT' && !e.altKey) return { kind: 'new', agent: e.shiftKey ? 'shell' : 'acp' };
  if (e.code === 'KeyC' && e.altKey && !e.shiftKey) return { kind: 'new', agent: 'codex' };
  if (e.code === 'KeyG' && e.altKey && !e.shiftKey) return { kind: 'new', agent: 'grok' };
  if (e.code === 'KeyG' && e.shiftKey && !e.altKey) return { kind: 'gitPane' };
  if (e.shiftKey) return null;
  if ((e.code === 'ArrowLeft' || e.code === 'ArrowRight') && e.altKey) {
    return { kind: 'teammate', dir: e.code === 'ArrowRight' ? 1 : -1 };
  }
  if (e.code === 'KeyW') return e.altKey ? null : { kind: 'close' };
  if (e.code === 'KeyR') return e.altKey ? null : { kind: 'restart' };
  if (e.code === 'Comma') return e.altKey ? null : { kind: 'settings' };
  if (e.code === 'KeyK') return e.altKey ? null : { kind: 'palette' };
  if (e.code === 'KeyO') return e.altKey ? null : { kind: 'openInWorkspace' };
  if (e.code === 'KeyJ') return e.altKey ? null : { kind: 'jump' };
  if (e.code === 'KeyB') return e.altKey ? null : { kind: 'board' };
  if (e.code === 'KeyG') return { kind: 'git' };
  if (e.code === 'KeyE') return e.altKey ? null : { kind: 'files' };
  if (e.code === 'KeyF') return e.altKey ? null : { kind: 'find' };
  if (e.code === 'Backslash') return e.altKey ? null : { kind: 'sidebar' };
  if (e.code === 'Digit0') return e.altKey ? { kind: 'overview' } : null;
  const m = /^Digit([1-9])$/.exec(e.code);
  if (!m) return null;
  const index = Number(m[1]) - 1;
  return { kind: e.altKey ? 'workspace' : 'agent', index };
}
