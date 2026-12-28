import type { Signal } from '@angular/core';

/** Where find is: `index` counts matches from the top, from 0 (-1: none). */
export interface FindState {
  index: number;
  total: number;
  /** Only the visible screen could be searched (no history here). */
  screenOnly?: boolean;
}

export const NO_MATCH: FindState = { index: -1, total: 0 };

/** Matches painted at once; any more are only counted. */
export const MAX_PAINTED = 2000;

/** A pane ⌘F can search. The newest match comes first; `findStep(-1)` goes to an older one. */
export interface Findable {
  readonly findState: Signal<FindState>;
  find(query: string): void;
  findStep(dir: 1 | -1): void;
  /** Find closed: drop the highlights, stay where the last match is. */
  findClear(): void;
  focus(): void;
}

/** Lower case with every index kept (`İ` lower-cases to two characters, so it stays). */
export function fold(s: string): string {
  const low = s.toLowerCase();
  if (low.length === s.length) return low;
  return Array.from(s, (c) => (c.toLowerCase().length === c.length ? c.toLowerCase() : c)).join('');
}

/** Start of each match of an already folded query, not overlapping. */
export function matchesIn(text: string, folded: string): number[] {
  const out: number[] = [];
  if (!folded) return out;
  const t = fold(text);
  for (let i = t.indexOf(folded); i !== -1; i = t.indexOf(folded, i + folded.length)) out.push(i);
  return out;
}

/** The match a step leads to, wrapping at both ends. */
export function stepped(s: FindState, dir: 1 | -1): number {
  return s.total ? (s.index + dir + s.total) % s.total : -1;
}

/** `[from, to)`: at most `max` of `total` matches, around the one at `at`. */
export function nearest(total: number, at: number, max: number): [number, number] {
  const from = Math.max(0, Math.min(at - (max >> 1), total - max));
  return [from, Math.min(total, from + max)];
}
