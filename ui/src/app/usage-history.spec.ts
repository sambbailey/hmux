import type { UsageHistoryDto, UsageWeekDto } from './api.service';
import { chartModel, dayLabels, latestPct, localDayBounds, summaryText, verdictText } from './usage-history';

const H = 3_600_000;
const DAY = 24 * H;
// Fri 27 Nov 2026 09:00 local → Fri 4 Dec 09:00 local.
const START = new Date(2026, 10, 27, 9, 0).getTime();
const END = new Date(2026, 11, 4, 9, 0).getTime();
const THU_9 = new Date(2026, 11, 3, 9, 0).getTime();

function week(start: number, end: number, burns: (number | null)[] = []): UsageWeekDto {
  const bounds = localDayBounds(start, 1, 9).filter((b) => b > start && b < end);
  const edges = [start, ...bounds, end];
  const days = edges.slice(0, -1).map((s, i) => ({ startMs: s, endMs: edges[i + 1], burn: burns[i] ?? null }));
  return {
    startMs: start,
    endMs: end,
    points: [
      { tMs: start + 2 * H, pct: 2 },
      { tMs: start + 2 * DAY, pct: 30 },
      { tMs: start + 3 * DAY, pct: 62 },
    ],
    days,
  };
}

function dto(over: Partial<UsageHistoryDto> = {}): UsageHistoryDto {
  return {
    nowMs: START + 3 * DAY + H,
    recording: true,
    recordingSinceMs: START - 5 * DAY,
    thisWeek: week(START, END, [4, 12, 1, 19, 17, 9, 3, 0]),
    lastWeek: week(START - 7 * DAY, START, []),
    verdict: { kind: 'onPace', projectedPct: 91, resetsAtMs: END },
    fiveHourPct: null,
    ...over,
  };
}

describe('localDayBounds', () => {
  it('returns ascending local midnights', () => {
    const b = localDayBounds(START);
    expect(b.length).toBe(15 + 8 + 1);
    for (let i = 0; i < b.length; i++) {
      const d = new Date(b[i]);
      expect([d.getHours(), d.getMinutes()]).toEqual([0, 0]);
      if (i) expect(b[i]).toBeGreaterThan(b[i - 1]);
    }
  });

  it('follows DST: a spring-forward day is 23 h', () => {
    const env = (globalThis as unknown as { process: { env: Record<string, string | undefined> } }).process.env;
    const prev = env['TZ'];
    env['TZ'] = 'Europe/London';
    try {
      // 29 Mar 2026: clocks go forward at 01:00.
      if (new Date(2026, 2, 29, 12).getTimezoneOffset() !== -60) return; // TZ not switchable here
      const b = localDayBounds(new Date(2026, 2, 28, 12).getTime(), 1, 3);
      const gaps = b.slice(1).map((t, i) => (t - b[i]) / H);
      expect(gaps).toContain(23);
    } finally {
      if (prev === undefined) delete env['TZ'];
      else env['TZ'] = prev;
    }
  });
});

describe('verdictText', () => {
  const now = START;
  it('on pace', () => {
    expect(verdictText({ kind: 'onPace', projectedPct: 91, resetsAtMs: THU_9 }, 62, now)).toEqual({
      text: 'On pace for 91% at reset (Thu 09:00)',
      level: 'ok',
    });
  });
  it('on pace takes the colour of the current level', () => {
    expect(verdictText({ kind: 'onPace', projectedPct: 99, resetsAtMs: THU_9 }, 75, now).level).toBe('warn');
  });
  it('hits the limit', () => {
    const at = new Date(2026, 11, 2, 14, 0).getTime();
    expect(verdictText({ kind: 'hitsLimit', atMs: at, resetsAtMs: THU_9 }, 80, now)).toEqual({
      text: 'On pace to hit the limit Wed 14:00, 19 h before reset',
      level: 'crit',
    });
  });
  it('reached', () => {
    expect(verdictText({ kind: 'reached', resetsAtMs: THU_9 }, 100, now)).toEqual({
      text: 'Limit reached, resets Thu 09:00',
      level: 'crit',
    });
  });
  it('not enough data', () => {
    expect(verdictText({ kind: 'notEnoughData' }, null, now)).toEqual({ text: 'Not enough data yet', level: 'ok' });
  });
});

describe('chartModel', () => {
  it("puts last week's point at the same x as this week's at equal offset", () => {
    const d = dto();
    const m = chartModel(d, 400, 200);
    const firstX = (p: string) => p.split(' ')[0].slice(1);
    expect(firstX(m.thisPath)).toBe(firstX(m.lastPath));
  });
  it('has y ticks, day ticks, a today marker and a projection', () => {
    const m = chartModel(dto(), 400, 200);
    expect(m.yTicks.map((t) => t.label)).toEqual(['0%', '50%', '100%']);
    expect(m.yTicks[0].y).toBeGreaterThan(m.yTicks[2].y);
    expect(m.xTicks.length).toBe(8);
    expect(m.todayX).not.toBeNull();
    expect(m.projectionPath.startsWith('M')).toBe(true);
  });
  it('has no projection when there is not enough data, and no today for stale weeks', () => {
    const m = chartModel(dto({ verdict: { kind: 'notEnoughData' }, nowMs: END + DAY }), 400, 200);
    expect(m.projectionPath).toBe('');
    expect(m.todayX).toBeNull();
  });
  it('is empty without weeks', () => {
    const m = chartModel(dto({ thisWeek: null, lastWeek: null }), 400, 200);
    expect(m.thisPath).toBe('');
    expect(m.xTicks).toEqual([]);
  });
});

describe('dayLabels', () => {
  it('marks partial ends and exactly one max', () => {
    const l = dayLabels(dto().thisWeek!);
    expect(l[0].partial).toBe('Fri from 09:00');
    expect(l[l.length - 1].partial).toBe('Fri until 09:00');
    expect(l[1].partial).toBeNull();
    expect(l.filter((x) => x.max).length).toBe(1);
    expect(l[3].max).toBe(true);
  });
  it('a no-data day has burn null and a zero day has 0', () => {
    const l = dayLabels(week(START, END, [0, null, 5]));
    expect(l[0].burn).toBe(0);
    expect(l[1].burn).toBeNull();
  });
});

describe('summaryText', () => {
  it('reads the verdict and per-day burn', () => {
    const t = summaryText(dto({ thisWeek: week(START, END, [4, null, 1]) }), START);
    expect(t).toContain('Weekly usage 62% used');
    expect(t).toContain('On pace for 91% at reset (Fri 09:00)');
    expect(t).toContain('Fri from 09:00 4 points');
    expect(t).toContain('no data');
  });
  it('says so when not recording or empty', () => {
    expect(summaryText(dto({ recording: false }), START)).toBe('Usage history is not recording.');
    expect(summaryText(dto({ thisWeek: null }), START)).toBe('No weekly usage recorded yet.');
  });
  it('latestPct is the last point', () => {
    expect(latestPct(dto())).toBe(62);
  });
});
