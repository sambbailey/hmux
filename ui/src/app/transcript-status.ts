import { TranscriptStats } from './api.service';

/** Whole-transcript totals, summed from each read's stats. */
export interface Totals {
  firstMs: number | null;
  lastMs: number | null;
  outTokens: number;
}

export const EMPTY_TOTALS: Totals = { firstMs: null, lastMs: null, outTokens: 0 };

/** Verbs for the running status line, cycled by the panel. */
export const VERBS: readonly string[] = ['Stewing', 'Cooking', 'Brewing', 'Crunching', 'Simmering', 'Pondering'];

export function addStats(t: Totals, s: TranscriptStats): Totals {
  const pick = (a: number | null, b: number | null, f: (x: number, y: number) => number) => (a === null ? b : b === null ? a : f(a, b));
  return {
    firstMs: pick(t.firstMs, s.first_ts_ms, Math.min),
    lastMs: pick(t.lastMs, s.last_ts_ms, Math.max),
    outTokens: t.outTokens + s.out_tokens,
  };
}

const pad2 = (n: number) => String(n).padStart(2, '0');

/** `7s`, `1m 05s`, `1h 02m`; negative time is `0s`. */
export function formatElapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${pad2(s % 60)}s`;
  return `${Math.floor(m / 60)}h ${pad2(m % 60)}m`;
}

const tidy = (n: number, unit: string) => `${n.toFixed(1).replace(/\.0$/, '')}${unit}`;

/** `842`, `77.1k`, `1.3M`. */
export function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return tidy(n / 1000, 'k');
  return tidy(n / 1_000_000, 'M');
}

/**
 * `Stewing… (40s · ↓ 77.1k)` while running, `Done in 40s · 77.1k tokens`
 * when finished; null before any timestamp is known.
 */
export function statusLine(t: Totals, running: boolean, nowMs: number, verb: string): string | null {
  if (t.firstMs === null) return null;
  if (running) return `${verb}… (${formatElapsed(nowMs - t.firstMs)} · ↓ ${formatTokens(t.outTokens)})`;
  return `Done in ${formatElapsed((t.lastMs ?? t.firstMs) - t.firstMs)} · ${formatTokens(t.outTokens)} tokens`;
}

/** Milliseconds since the last record while running and past the threshold, else null. */
export function stuckFor(t: Totals, running: boolean, nowMs: number, thresholdMs: number): number | null {
  if (!running || t.lastMs === null) return null;
  const idle = nowMs - t.lastMs;
  return idle > thresholdMs ? idle : null;
}
