/** Dictation helpers shared by the voice service, the mic pill and the voice bar. */

/** One `voice:event` from the engine (see src-tauri/src/voice/protocol.rs). */
export type VoiceEvent =
  | { t: 'text'; settled: string; volatile: string }
  | { t: 'level'; rms: number }
  | { t: 'error'; code: 'denied' | 'unsupported' | 'engine'; msg: string }
  | { t: 'ended' };

type KeyLike = Pick<KeyboardEvent, 'code' | 'altKey' | 'metaKey' | 'ctrlKey'>;

/** Hold ⌥Space to dictate. */
export function isVoiceHotkey(e: KeyLike): boolean {
  return e.code === 'Space' && e.altKey && !e.metaKey && !e.ctrlKey;
}

/** Every tab but a local Claude Code terminal, which has its own `/voice`. */
export function isVoiceEligible(a: { kind: string; claudeActive?: boolean }): boolean {
  return !(a.kind === 'shell' && a.claudeActive);
}

/** Settled and still-changing text as one string. */
export function joinVoiceText(settled: string, volatile: string): string {
  return [settled.trim(), volatile.trim()].filter(Boolean).join(' ');
}

/**
 * Puts `text` into `draft` at `at`, replacing the `prevLen` characters this
 * session inserted there before. A space goes in front when the character
 * before `at` is not whitespace. `len` is what now sits at `at`.
 */
export function spliceDraft(draft: string, at: number, prevLen: number, text: string): { draft: string; len: number } {
  const before = draft.slice(0, at);
  const after = draft.slice(at + prevLen);
  const ins = text && before && !/\s$/.test(before) ? ' ' + text : text;
  return { draft: before + ins + after, len: ins.length };
}
