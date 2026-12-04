import type { UsageHistoryDto, UsageVerdictDto, UsageWeekDto } from './api.service';
import { clock, usageLevel, type UsageLevel } from './usage';

const WEEK_MS = 7 * 86_400_000;
const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

/** Chart plot-area insets (room for axis labels). */
export const CHART_PAD = { left: 34, right: 12, top: 10, bottom: 20 };

/** "Thu 09:00": local weekday and time. */
function dayTime(ms: number): string {
  return `${WEEKDAYS[new Date(ms).getDay()]} ${clock(ms)}`;
}

/** Ascending local midnights, `daysBack` before today to `daysForward` after (DST-correct). */
export function localDayBounds(nowMs: number, daysBack = 15, daysForward = 8): number[] {
  const now = new Date(nowMs);
  const out: number[] = [];
  for (let i = -daysBack; i <= daysForward; i++) {
    out.push(new Date(now.getFullYear(), now.getMonth(), now.getDate() + i).getTime());
  }
  return out;
}

/** The latest this-week percent, or null. */
export function latestPct(d: UsageHistoryDto): number | null {
  const p = d.thisWeek?.points;
  return p && p.length ? p[p.length - 1].pct : null;
}

/** The verdict sentence and its colour level. */
export function verdictText(v: UsageVerdictDto, pct: number | null, nowMs: number): { text: string; level: UsageLevel } {
  void nowMs;
  switch (v.kind) {
    case 'onPace':
      return {
        text: `On pace for ${Math.round(v.projectedPct)}% at reset (${dayTime(v.resetsAtMs)})`,
        level: pct == null ? 'ok' : usageLevel(pct),
      };
    case 'hitsLimit': {
      const hours = Math.max(0, Math.round((v.resetsAtMs - v.atMs) / 3_600_000));
      return { text: `On pace to hit the limit ${dayTime(v.atMs)}, ${hours} h before reset`, level: 'crit' };
    }
    case 'reached':
      return { text: `Limit reached, resets ${dayTime(v.resetsAtMs)}`, level: 'crit' };
    default:
      return { text: 'Not enough data yet', level: 'ok' };
  }
}

export interface ChartModel {
  thisPath: string;
  lastPath: string;
  projectionPath: string;
  xTicks: { x: number; label: string }[];
  yTicks: { y: number; label: string }[];
  todayX: number | null;
}

/** SVG geometry for the weekly curve in a `w` × `h` viewBox. */
export function chartModel(d: UsageHistoryDto, w: number, h: number): ChartModel {
  const { left, right, top, bottom } = CHART_PAD;
  const pw = w - left - right;
  const ph = h - top - bottom;
  const week = d.thisWeek ?? d.lastWeek;
  const x = (offsetMs: number) => left + (Math.min(Math.max(offsetMs, 0), WEEK_MS) / WEEK_MS) * pw;
  const y = (pct: number) => top + (1 - Math.min(Math.max(pct, 0), 100) / 100) * ph;
  const path = (pts: [number, number][]) =>
    pts.map(([px, py], i) => `${i ? 'L' : 'M'}${px.toFixed(1)} ${py.toFixed(1)}`).join(' ');
  const curve = (wk: UsageWeekDto | null) => (wk ? path(wk.points.map((p) => [x(p.tMs - wk.startMs), y(p.pct)])) : '');
  const yTicks = [0, 50, 100].map((p) => ({ y: y(p), label: `${p}%` }));
  if (!week) return { thisPath: '', lastPath: '', projectionPath: '', xTicks: [], yTicks, todayX: null };

  let projectionPath = '';
  const tw = d.thisWeek;
  const latest = tw && tw.points.length ? tw.points[tw.points.length - 1] : null;
  if (tw && latest) {
    const from: [number, number] = [x(latest.tMs - tw.startMs), y(latest.pct)];
    if (d.verdict.kind === 'onPace') {
      projectionPath = path([from, [x(d.verdict.resetsAtMs - tw.startMs), y(d.verdict.projectedPct)]]);
    } else if (d.verdict.kind === 'hitsLimit') {
      projectionPath = path([from, [x(d.verdict.atMs - tw.startMs), y(100)]]);
    }
  }
  const xTicks = week.days.map((day) => ({
    x: x((day.startMs + day.endMs) / 2 - week.startMs),
    label: WEEKDAYS[new Date(day.startMs).getDay()],
  }));
  const todayX = tw && d.nowMs >= tw.startMs && d.nowMs <= tw.endMs ? x(d.nowMs - tw.startMs) : null;
  return {
    thisPath: curve(d.thisWeek),
    lastPath: curve(d.lastWeek),
    projectionPath,
    xTicks,
    yTicks,
    todayX,
  };
}

export interface DayLabel {
  label: string;
  burn: number | null;
  /** "Fri from 09:00" / "Thu until 09:00" for a day clipped by the week. */
  partial: string | null;
  /** The biggest day (at most one). */
  max: boolean;
}

function isMidnight(ms: number): boolean {
  const d = new Date(ms);
  return d.getHours() === 0 && d.getMinutes() === 0 && d.getSeconds() === 0 && d.getMilliseconds() === 0;
}

/** Bar labels for each local day of `week`. */
export function dayLabels(week: UsageWeekDto): DayLabel[] {
  let maxI = -1;
  week.days.forEach((d, i) => {
    if (d.burn != null && d.burn > 0 && (maxI < 0 || d.burn > (week.days[maxI].burn ?? 0))) maxI = i;
  });
  return week.days.map((d, i) => {
    const label = WEEKDAYS[new Date(d.startMs).getDay()];
    let partial: string | null = null;
    if (!isMidnight(d.startMs)) partial = `${label} from ${clock(d.startMs)}`;
    else if (!isMidnight(d.endMs)) partial = `${label} until ${clock(d.endMs)}`;
    return { label, burn: d.burn, partial, max: i === maxI };
  });
}

/** One screen-reader sentence for the whole view. */
export function summaryText(d: UsageHistoryDto, nowMs: number): string {
  if (!d.recording) return 'Usage history is not recording.';
  const pct = latestPct(d);
  if (!d.thisWeek || pct == null) return 'No weekly usage recorded yet.';
  const v = verdictText(d.verdict, pct, nowMs).text;
  const days = dayLabels(d.thisWeek)
    .map((l) => `${l.partial ?? l.label} ${l.burn == null ? 'no data' : `${l.burn} points`}`)
    .join(', ');
  return `Weekly usage ${Math.round(pct)}% used. ${v}. Burned per day: ${days}.`;
}
