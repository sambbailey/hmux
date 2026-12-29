/** Dictation helpers shared by the voice service, the mic pill and the voice bar. */

import type { AgentDto } from './api.service';
import { effectiveKind } from './status';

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

/** Every tab but Claude Code (a Claude Code tab, or a Terminal running `claude`), which has its own `/voice`. */
export function isVoiceEligible(a: Pick<AgentDto, 'kind' | 'claudeActive'>): boolean {
  return effectiveKind(a) !== 'claude';
}

/** Settled and still-changing text as one string. */
export function joinVoiceText(settled: string, volatile: string): string {
  return [settled.trim(), volatile.trim()].filter(Boolean).join(' ');
}

function words(text: string): Intl.SegmentData[] {
  return [...new Intl.Segmenter(undefined, { granularity: 'word' }).segment(text)].filter((s) => s.isWordLike);
}

export function countWords(text: string): number {
  return words(text).length;
}

/** `text` without its first `n` words and the punctuation that closes them. */
export function dropWords(text: string, n: number): string {
  if (n <= 0) return text;
  const last = words(text)[n - 1];
  if (!last) return '';
  return text.slice(last.index + last.segment.length).replace(/^["'”’)\]]*[\s.,!?;:…。、，！？；：]+/, '');
}

/**
 * What to send a terminal that already holds `typed` so it reads `next`: one
 * DEL per code point past the common start, then the new tail. Null when that
 * would erase a character made of several code points (an emoji with a variant
 * selector, a Devanagari cluster): apps disagree on how many DELs those take,
 * and one too many eats the user's own text.
 */
export function typingDelta(typed: string, next: string): string | null {
  const a = [...typed], b = [...next];
  let same = 0;
  while (same < a.length && same < b.length && a[same] === b[same]) same++;
  if (same < a.length) {
    const keep = a.slice(0, same).join('').length;
    for (const { segment, index } of new Intl.Segmenter().segment(typed)) {
      if (index + segment.length > keep && [...segment].length > 1) return null;
    }
  }
  return '\x7f'.repeat(a.length - same) + b.slice(same).join('');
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

/** Elapsed ms as m:ss. */
export function voiceClock(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** Shape of the five level bars: the middle one tallest. */
const BAR_WEIGHTS = [0.45, 0.8, 1, 0.7, 0.5];

/** Heights in px (3–14) of the five level bars for an input level 0–1. */
export function voiceBars(level: number): number[] {
  return BAR_WEIGHTS.map((w) => 3 + Math.round(11 * w * Math.max(0, Math.min(1, level))));
}
