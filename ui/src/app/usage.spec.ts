import type { UsageDto, UsageStatusDto } from './api.service';
import {
  effectivePct,
  formatCountdown,
  freshnessFooter,
  formatWhen,
  gauges,
  hasUsage,
  isStale,
  resetLine,
  staleFooter,
  usageLevel,
} from './usage';

// Sat 28 Nov 2026 20:38 local time.
const NOW = new Date(2026, 10, 28, 20, 38).getTime();
const sec = (ms: number) => Math.floor(ms / 1000);
const MIN = 60_000;
const HOUR = 60 * MIN;
// Mon 30 Nov 2026 09:00 local.
const MON_9 = new Date(2026, 10, 30, 9, 0).getTime();

const usage = (over: Partial<UsageDto> = {}): UsageDto => ({
  fiveHour: { pct: 26.4, resetsAt: sec(NOW + 72 * MIN) },
  sevenDay: { pct: 71, resetsAt: sec(MON_9) },
  observedMs: NOW - 30_000,
  source: 'statusline',
  ...over,
});

describe('usage formatting', () => {
  it('levels: orange at 70, red at 90', () => {
    expect(usageLevel(0)).toBe('ok');
    expect(usageLevel(69)).toBe('ok');
    expect(usageLevel(70)).toBe('warn');
    expect(usageLevel(89)).toBe('warn');
    expect(usageLevel(90)).toBe('crit');
    expect(usageLevel(100)).toBe('crit');
  });

  it('HH:mm within 24 h, else weekday + HH:mm', () => {
    expect(formatWhen(NOW + 72 * MIN, NOW)).toBe('21:50');
    expect(formatWhen(NOW + 23 * HOUR, NOW)).toBe('19:38');
    expect(formatWhen(MON_9, NOW)).toBe('Mon 09:00');
  });

  it('countdowns', () => {
    expect(formatCountdown(72 * MIN)).toBe('1h 12m');
    expect(formatCountdown(12 * MIN + 59_000)).toBe('12m');
    expect(formatCountdown(20_000)).toBe('<1m');
    expect(formatCountdown(5 * HOUR)).toBe('5h 0m');
  });

  it('reset lines: countdown only within a day; passed → "reset"', () => {
    const u = usage();
    expect(resetLine(u.fiveHour!, NOW)).toBe('resets 21:50 · in 1h 12m');
    expect(resetLine(u.sevenDay!, NOW)).toBe('resets Mon 09:00');
    expect(resetLine({ pct: 10, resetsAt: sec(NOW - MIN) }, NOW)).toBe('reset');
    expect(resetLine({ pct: 10, resetsAt: null }, NOW)).toBe('');
  });

  it('a passed reset shows 0%', () => {
    expect(effectivePct({ pct: 88, resetsAt: sec(NOW - 1000) }, NOW)).toBe(0);
    expect(effectivePct({ pct: 88.6, resetsAt: sec(NOW + HOUR) }, NOW)).toBe(89);
    expect(effectivePct({ pct: 88, resetsAt: null }, NOW)).toBe(88);
  });

  it('gauges: session then week, with titles, levels and aria text', () => {
    const g = gauges(usage({ sevenDay: { pct: 96, resetsAt: sec(MON_9) } }), NOW);
    expect(g.map((x) => [x.key, x.label, x.title, x.pct, x.level])).toEqual([
      ['session', 'Session', 'Session · 5h window', 26, 'ok'],
      ['week', 'Week', 'Week', 96, 'crit'],
    ]);
    expect(g[0].aria).toBe('5-hour window: 26% used, resets 21:50 · in 1h 12m');
    expect(g[1].aria).toBe('Week: 96% used, resets Mon 09:00');
  });

  it('gauges skip missing windows; reset passed → 0% ok', () => {
    const g = gauges(usage({ fiveHour: null, sevenDay: { pct: 99, resetsAt: sec(NOW - HOUR) } }), NOW);
    expect(g.map((x) => [x.key, x.pct, x.level, x.resets])).toEqual([['week', 0, 'ok', 'reset']]);
  });

  it('hidden with no data', () => {
    expect(hasUsage(null)).toBe(false);
    expect(hasUsage(usage({ fiveHour: null, sevenDay: null }))).toBe(false);
    expect(hasUsage(usage())).toBe(true);
    expect(gauges(null, NOW)).toEqual([]);
  });

  it('stale after 6 h with an "Updated" footer', () => {
    expect(isStale(usage(), NOW)).toBe(false);
    expect(staleFooter(usage(), NOW)).toBeNull();
    const old = usage({ observedMs: NOW - 6 * HOUR - 1 });
    expect(isStale(old, NOW)).toBe(true);
    expect(staleFooter(old, NOW)).toBe('Updated 14:37');
    expect(staleFooter(usage({ observedMs: NOW - 30 * HOUR }), NOW)).toBe('Updated Fri 14:38');
  });

  it('freshness footer: age and source', () => {
    const f = (over: Partial<UsageDto>, status = null as UsageStatusDto | null, now = NOW) =>
      freshnessFooter(usage(over), status, now);
    expect(f({})).toBe('Updated just now · via statusline');
    expect(f({ observedMs: NOW - 3 * MIN - 10_000, source: 'claude_code' })).toBe('Updated 3m ago · via Claude Code');
    expect(f({ observedMs: NOW - 2 * HOUR - 5 * MIN, source: 'desktop' })).toBe('Updated 2h ago · via desktop app');
  });

  it('freshness footer: backoff shows the next check, otherwise omitted', () => {
    const u = usage({ source: 'claude_code' });
    expect(freshnessFooter(u, { nextCheckMs: NOW + 4 * MIN + 5_000, backingOff: true }, NOW)).toBe(
      'Updated just now · via Claude Code · next check in 4m',
    );
    expect(freshnessFooter(u, { nextCheckMs: NOW + 4 * MIN, backingOff: false }, NOW)).toBe(
      'Updated just now · via Claude Code',
    );
    expect(freshnessFooter(u, { nextCheckMs: null, backingOff: true }, NOW)).toBe('Updated just now · via Claude Code');
  });

  it('freshness footer: stale data keeps the plain "Updated <time>" footer', () => {
    const old = usage({ observedMs: NOW - 7 * HOUR, source: 'claude_code' });
    expect(freshnessFooter(old, null, NOW)).toBe('Updated 13:38');
  });
});
