import { TranscriptStats } from './api.service';
import { EMPTY_TOTALS, Totals, VERBS, addStats, formatElapsed, formatTokens, statusLine, stuckFor } from './transcript-status';

const stats = (first: number | null, last: number | null, tokens: number): TranscriptStats => ({ first_ts_ms: first, last_ts_ms: last, out_tokens: tokens, tool_count: 0 });
const totals = (firstMs: number | null, lastMs: number | null, outTokens: number): Totals => ({ firstMs, lastMs, outTokens });

describe('addStats', () => {
  it('takes the earliest start, the latest end and sums tokens', () => {
    let t = addStats(EMPTY_TOTALS, stats(1000, 5000, 10));
    t = addStats(t, stats(6000, 9000, 20));
    expect(t).toEqual({ firstMs: 1000, lastMs: 9000, outTokens: 30 });
  });

  it('keeps what it had when a read saw no timestamps', () => {
    const t = addStats(totals(1000, 2000, 5), stats(null, null, 0));
    expect(t).toEqual({ firstMs: 1000, lastMs: 2000, outTokens: 5 });
    expect(addStats(EMPTY_TOTALS, stats(null, null, 0))).toEqual(EMPTY_TOTALS);
  });
});

describe('formatElapsed', () => {
  it('writes seconds, minutes and hours', () => {
    expect(formatElapsed(7_400)).toBe('7s');
    expect(formatElapsed(40_000)).toBe('40s');
    expect(formatElapsed(65_000)).toBe('1m 05s');
    expect(formatElapsed(3_720_000)).toBe('1h 02m');
  });

  it('clamps negative time to zero', () => {
    expect(formatElapsed(-5_000)).toBe('0s');
  });
});

describe('formatTokens', () => {
  it('writes small counts whole and large ones in k', () => {
    expect(formatTokens(842)).toBe('842');
    expect(formatTokens(77_100)).toBe('77.1k');
    expect(formatTokens(1_000)).toBe('1k');
    expect(formatTokens(0)).toBe('0');
    expect(formatTokens(1_250_000)).toBe('1.3M');
  });
});

describe('statusLine', () => {
  it('shows verb, elapsed since the start and tokens while running', () => {
    expect(statusLine(totals(0, 30_000, 77_100), true, 40_000, 'Stewing')).toBe('Stewing… (40s · ↓ 77.1k)');
  });

  it('shows the finished duration, from first to last record', () => {
    expect(statusLine(totals(0, 40_000, 77_100), false, 999_999, 'Stewing')).toBe('Done in 40s · 77.1k tokens');
  });

  it('is null without timestamps, and never shows negative time', () => {
    expect(statusLine(EMPTY_TOTALS, true, 5_000, 'Stewing')).toBeNull();
    expect(statusLine(totals(10_000, 10_000, 0), true, 5_000, 'Stewing')).toBe('Stewing… (0s · ↓ 0)');
  });
});

describe('stuckFor', () => {
  it('returns the idle time only while running and past the threshold', () => {
    expect(stuckFor(totals(0, 10_000, 0), true, 50_000, 30_000)).toBe(40_000);
    expect(stuckFor(totals(0, 10_000, 0), true, 30_000, 30_000)).toBeNull();
    expect(stuckFor(totals(0, 10_000, 0), false, 50_000, 30_000)).toBeNull();
    expect(stuckFor(EMPTY_TOTALS, true, 50_000, 30_000)).toBeNull();
  });
});

describe('VERBS', () => {
  it('has at least a few distinct verbs', () => {
    expect(new Set(VERBS).size).toBeGreaterThanOrEqual(4);
  });
});
