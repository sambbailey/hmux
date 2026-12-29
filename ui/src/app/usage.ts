import type { AgentLimitsDto, UsageDto, UsageStatusDto, UsageVerdictDto, UsageWindowDto } from './api.service';

/** Amber at/above this percentage. */
export const WARN_PCT = 70;
/** Red at/above this percentage. */
export const CRIT_PCT = 90;
/** Older observations are shown dimmed with an "Updated" time. */
export const STALE_MS = 6 * 60 * 60 * 1000;

const DAY_MS = 24 * 60 * 60 * 1000;
export const SESSION_WINDOW_MS = 5 * 60 * 60 * 1000;
export const WEEK_WINDOW_MS = 7 * DAY_MS;
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

export type UsageLevel = 'ok' | 'warn' | 'crit';

export interface Gauge {
  /** 'session' and 'week', or another window's length. */
  key: string;
  /** Short label in the bar. */
  label: string;
  /** Row title in the popover. */
  title: string;
  /** Whole percent, 0–100 (0 once the window has reset). */
  pct: number;
  level: UsageLevel;
  /** "resets 21:50 · in 1h 12m", "resets Mon 09:00", "reset", or "". */
  resets: string;
  /** Full sentence for screen readers. */
  aria: string;
}

export function usageLevel(pct: number): UsageLevel {
  if (pct >= CRIT_PCT) return 'crit';
  if (pct >= WARN_PCT) return 'warn';
  return 'ok';
}

/** True once the window's reset time has passed. */
export function hasReset(w: UsageWindowDto, nowMs: number): boolean {
  return w.resetsAt != null && w.resetsAt * 1000 <= nowMs;
}

/** Whole percent used now: 0 after the reset, else the observed value. */
export function effectivePct(w: UsageWindowDto, nowMs: number): number {
  if (hasReset(w, nowMs)) return 0;
  return Math.round(Math.min(100, Math.max(0, w.pct)));
}

const pad = (n: number) => String(n).padStart(2, '0');

/** Local HH:mm. */
export function clock(ms: number): string {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** HH:mm within 24 h of `nowMs`, else short weekday + HH:mm (local time). */
export function formatWhen(ms: number, nowMs: number): string {
  if (Math.abs(ms - nowMs) < DAY_MS) return clock(ms);
  return `${WEEKDAYS[new Date(ms).getDay()]} ${clock(ms)}`;
}

/** "1h 12m", "12m", "<1m". */
export function formatCountdown(ms: number): string {
  const mins = Math.floor(ms / 60_000);
  if (mins < 1) return '<1m';
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return h ? `${h}h ${m}m` : `${m}m`;
}

/** The popover's muted reset line. */
export function resetLine(w: UsageWindowDto, nowMs: number): string {
  if (w.resetsAt == null) return '';
  if (hasReset(w, nowMs)) return 'reset';
  const at = w.resetsAt * 1000;
  // Past a week a weekday no longer names one day.
  if (at - nowMs > WEEK_WINDOW_MS) return `resets ${new Date(at).getDate()} ${MONTHS[new Date(at).getMonth()]}`;
  const when = formatWhen(at, nowMs);
  return at - nowMs < DAY_MS ? `resets ${when} · in ${formatCountdown(at - nowMs)}` : `resets ${when}`;
}

/** Where a window ends up at the current pace. */
export interface Forecast {
  /** Percent at the reset (100 when it runs out), for the faded part of the bar. */
  pct: number;
  /** "On pace for 78%", "Usually ends around 55%", "Runs out at 21:36, 1h 14m early" or "Limit reached". */
  text: string;
  /** It runs out before the reset: when ("21:36"), for the title bar. */
  out: string | null;
  level: UsageLevel;
}

/** "3m", "1h 14m", "2d 3h". */
function formatEarly(ms: number): string {
  if (ms < DAY_MS) return formatCountdown(ms);
  const hours = Math.floor(ms / 3_600_000);
  return `${Math.floor(hours / 24)}d ${hours % 24}h`;
}

// Forecasts are shown coarsely, so each new reading does not move them.
const PCT_STEP = 5;
const TIME_STEP_MS = 15 * 60_000;
/** Losing this share of the window to a run-out is amber, more than the second red. */
const WARN_EARLY = 0.1;
const CRIT_EARLY = 0.3;
/** A run-out this close is shown to the minute. */
const EXACT_WITHIN_MS = 30 * 60_000;

/** To the nearest step, never below what is already used. */
function roundPct(pct: number, used: number): number {
  return Math.max(used, Math.round(pct / PCT_STEP) * PCT_STEP);
}

/** To the nearest quarter hour, but still before the reset. */
function roundTime(atMs: number, resetsAtMs: number): number {
  const near = Math.round(atMs / TIME_STEP_MS) * TIME_STEP_MS;
  return near < resetsAtMs ? near : near - TIME_STEP_MS;
}

/** The forecast to show for a window, or null: too early, too old, or already reset. */
export function forecast(
  v: UsageVerdictDto | null | undefined,
  nowMs: number,
  used = 0,
  windowMs = SESSION_WINDOW_MS,
): Forecast | null {
  if (!v || v.kind === 'notEnoughData' || v.resetsAtMs <= nowMs) return null;
  if (v.kind === 'reached') return { pct: 100, text: 'Limit reached', out: null, level: 'crit' };
  if (v.kind === 'onPace') {
    const pct = roundPct(v.projectedPct, used);
    return { pct, text: `On pace for ${pct}%`, out: null, level: 'ok' };
  }
  if (v.kind === 'usual') {
    const pct = roundPct(v.projectedPct, used);
    return { pct, text: `Usually ends around ${pct}%`, out: null, level: 'ok' };
  }
  if (v.atMs <= nowMs) return null;
  const exact = v.atMs - nowMs < EXACT_WITHIN_MS;
  const shown = exact ? v.atMs : roundTime(v.atMs, v.resetsAtMs);
  const when = (exact ? '' : '~') + formatWhen(shown, nowMs);
  const at = exact ? `at ${when}` : when;
  const early = v.resetsAtMs - shown;
  const share = early / windowMs;
  const level = share > CRIT_EARLY ? 'crit' : share >= WARN_EARLY ? 'warn' : 'ok';
  return { pct: 100, text: `Runs out ${at}, ${formatEarly(early)} early`, out: when, level };
}

export function isStale(u: Pick<UsageDto, 'observedMs'>, nowMs: number): boolean {
  return nowMs - u.observedMs > STALE_MS;
}

/** True when there is something to show. */
export function hasUsage(u: UsageDto | null | undefined): u is UsageDto {
  return !!u && (!!u.fiveHour || !!u.sevenDay);
}

function gauge(key: string, label: string, title: string, long: string, w: UsageWindowDto, nowMs: number): Gauge {
  const pct = effectivePct(w, nowMs);
  const resets = resetLine(w, nowMs);
  return { key, label, title, pct, level: usageLevel(pct), resets, aria: `${long}: ${pct}% used` + (resets ? `, ${resets}` : '') };
}

/** The bar's gauges, session first; windows without data are left out. */
export function gauges(u: UsageDto | null | undefined, nowMs: number): Gauge[] {
  const out: Gauge[] = [];
  if (u?.fiveHour) out.push(gauge('session', 'Session', 'Session · 5h window', '5-hour window', u.fiveHour, nowMs));
  if (u?.sevenDay) out.push(gauge('week', 'Week', 'Week', 'Week', u.sevenDay, nowMs));
  return out;
}

/** What to call a window this long: in the bar, and in the card. */
function windowName(minutes: number | null): [label: string, title: string] {
  if (minutes == null) return ['Limit', 'Limit'];
  const days = minutes / 1440;
  if (days >= 28 && days <= 31) return ['Month', `Month · ${Math.round(days)}-day window`];
  if (days === 7) return ['Week', 'Week'];
  if (days === 1) return ['Day', 'Day'];
  if (days > 1) return [`${Math.round(days)} days`, `${Math.round(days)}-day window`];
  const hours = Math.max(1, Math.round(minutes / 60));
  return ['Session', `Session · ${hours}h window`];
}

/** A Codex or Grok Build account's gauges, shortest window first. */
export function limitGauges(l: AgentLimitsDto | null | undefined, nowMs: number): Gauge[] {
  return (l?.windows ?? []).map((w) => {
    const [label, title] = windowName(w.minutes);
    return gauge(label.toLowerCase(), label, title, title, w, nowMs);
  });
}

/** Popover footer for stale data ("Updated 14:02"), else null. */
export function staleFooter(u: Pick<UsageDto, 'observedMs'>, nowMs: number): string | null {
  return isStale(u, nowMs) ? `Updated ${formatWhen(u.observedMs, nowMs)}` : null;
}

const SOURCE_LABEL: Record<UsageDto['source'], string> = {
  statusline: 'statusline',
  claude_code: 'Claude Code',
  claude_tab: 'Claude tab',
  desktop: 'desktop app',
};

/** Card footer in a Codex or Grok Build tab: "Updated 3m ago". */
export function limitsFooter(l: AgentLimitsDto, nowMs: number): string {
  return staleFooter(l, nowMs) ?? `Updated ${ago(Math.max(0, nowMs - l.observedMs))}`;
}

/** "just now", "3m ago", "2h ago". */
function ago(ms: number): string {
  if (ms < 60_000) return 'just now';
  const mins = Math.floor(ms / 60_000);
  return mins < 60 ? `${mins}m ago` : `${Math.floor(mins / 60)}h ago`;
}

/**
 * Card footer: "Updated 3m ago · via Claude Code", plus "· next check in 4m"
 * while polling is backing off. Data over 6 h old keeps the plain
 * "Updated <time>" ([`staleFooter`]).
 */
export function freshnessFooter(u: UsageDto, status: UsageStatusDto | null, nowMs: number): string {
  const stale = staleFooter(u, nowMs);
  if (stale) return stale;
  let out = `Updated ${ago(Math.max(0, nowMs - u.observedMs))} · via ${SOURCE_LABEL[u.source]}`;
  if (status?.backingOff && status.nextCheckMs != null) {
    out += ` · next check in ${formatCountdown(Math.max(0, status.nextCheckMs - nowMs))}`;
  }
  return out;
}
