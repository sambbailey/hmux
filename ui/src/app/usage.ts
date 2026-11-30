import type { UsageDto, UsageStatusDto, UsageWindowDto } from './api.service';

/** Amber at/above this percentage. */
export const WARN_PCT = 70;
/** Red at/above this percentage. */
export const CRIT_PCT = 90;
/** Older observations are shown dimmed with an "Updated" time. */
export const STALE_MS = 6 * 60 * 60 * 1000;

const DAY_MS = 24 * 60 * 60 * 1000;
const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

export type UsageLevel = 'ok' | 'warn' | 'crit';

export interface Gauge {
  key: 'session' | 'week';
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
  const when = formatWhen(at, nowMs);
  return at - nowMs < DAY_MS ? `resets ${when} · in ${formatCountdown(at - nowMs)}` : `resets ${when}`;
}

export function isStale(u: UsageDto, nowMs: number): boolean {
  return nowMs - u.observedMs > STALE_MS;
}

/** True when there is something to show. */
export function hasUsage(u: UsageDto | null | undefined): u is UsageDto {
  return !!u && (!!u.fiveHour || !!u.sevenDay);
}

/** The bar's gauges, session first; windows without data are left out. */
export function gauges(u: UsageDto | null | undefined, nowMs: number): Gauge[] {
  if (!u) return [];
  const out: Gauge[] = [];
  const add = (key: Gauge['key'], label: string, title: string, long: string, w: UsageWindowDto | null) => {
    if (!w) return;
    const pct = effectivePct(w, nowMs);
    const resets = resetLine(w, nowMs);
    out.push({
      key,
      label,
      title,
      pct,
      level: usageLevel(pct),
      resets,
      aria: `${long}: ${pct}% used` + (resets ? `, ${resets}` : ''),
    });
  };
  add('session', 'Session', 'Session · 5h window', '5-hour window', u.fiveHour);
  add('week', 'Week', 'Week', 'Week', u.sevenDay);
  return out;
}

/** Popover footer for stale data ("Updated 14:02"), else null. */
export function staleFooter(u: UsageDto, nowMs: number): string | null {
  return isStale(u, nowMs) ? `Updated ${formatWhen(u.observedMs, nowMs)}` : null;
}

const SOURCE_LABEL: Record<UsageDto['source'], string> = {
  statusline: 'statusline',
  claude_code: 'Claude Code',
  desktop: 'desktop app',
};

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
