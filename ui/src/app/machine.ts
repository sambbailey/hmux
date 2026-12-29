import type { MachineLoadDto, MachineSimDto, MachineStatsDto } from './api.service';

/** Tabs named in the card; the rest share one line. */
const MAX_TABS = 5;

export interface LoadRow {
  key: string;
  name: string;
  cpu: string;
  mem: string;
  /** Not one of the user's tabs. */
  muted: boolean;
  /** Part of the row above. */
  nested?: boolean;
  /** What it is, after the name. */
  kind?: string;
}

/** Rows under a heading of their own. */
export interface LoadGroup {
  title: string;
  rows: LoadRow[];
}

/** "18.5 GB", "640 MB": as Activity Monitor writes them (1 GB = 1024 MB). */
export function memText(bytes: number): string {
  const mb = bytes / 1024 ** 2;
  // 1023.6 MB would read "1024 MB".
  return Math.round(mb) >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${Math.round(mb)} MB`;
}

export function memPct(s: MachineStatsDto): number {
  return s.memTotalBytes > 0 ? Math.min(100, Math.round((s.memUsedBytes / s.memTotalBytes) * 100)) : 0;
}

export type Level = 'ok' | 'warn' | 'crit';

/** From which percent a reading turns amber, then red. */
export const CPU_HIGH = { warn: 80, crit: 95 };
export const MEM_HIGH = { warn: 80, crit: 92 };

export function level(pct: number, high: { warn: number; crit: number }): Level {
  return pct >= high.crit ? 'crit' : pct >= high.warn ? 'warn' : 'ok';
}

/** By percent, or sooner when macOS itself says memory runs low. */
export function memLevel(s: MachineStatsDto): Level {
  const at = level(memPct(s), MEM_HIGH);
  if (at === 'crit' || s.pressure === 'critical') return 'crit';
  return s.pressure === 'warn' ? 'warn' : at;
}

/** "22.7 of 32 GB · pressure normal" */
export function memLine(s: MachineStatsDto): string {
  const gb = (n: number) => (n / 1024 ** 3).toFixed(1).replace(/\.0$/, '');
  const pressure = { normal: 'pressure normal', warn: 'running low', critical: 'almost out' }[s.pressure];
  return `${gb(s.memUsedBytes)} of ${gb(s.memTotalBytes)} GB · ${pressure}`;
}

const cpuText = (pct: number | null) => (pct === null ? '–' : `${Math.round(pct)}%`);

export function loadGroups(s: MachineStatsDto): LoadGroup[] {
  const row = (key: string, name: string, l: MachineLoadDto, muted: boolean, more: Partial<LoadRow> = {}): LoadRow => ({ key, name, cpu: cpuText(l.cpuPct), mem: memText(l.memBytes), muted, ...more });
  const nested = (sims: MachineSimDto[] = []) => sims.map((d) => row(d.udid, d.name, d, true, { nested: true }));
  // One tab too many takes the line that would say "1 more tab".
  const shown = s.tabs.length <= MAX_TABS + 1 ? s.tabs : s.tabs.slice(0, MAX_TABS);
  const rest = s.tabs.slice(shown.length);
  const tabs = shown.flatMap((t) => [row(t.agentId, t.name, t, false), ...nested(t.sims)]);
  if (rest.length) {
    const sum: MachineLoadDto = {
      cpuPct: rest.some((t) => t.cpuPct === null) ? null : rest.reduce((n, t) => n + t.cpuPct!, 0),
      memBytes: rest.reduce((n, t) => n + t.memBytes, 0),
    };
    tabs.push(row('+rest', `${rest.length} more tabs`, sum, true));
  }
  const own = s.sims ?? [];
  const others = own.map((d) => row(d.udid, d.name, d, false, { kind: 'simulator' }));
  if (s.simRendering) others.push(row('+rendering', 'Simulator rendering', s.simRendering, true));
  others.push(row('+hmux', 'hmux', s.hmux, true), row('+other', 'Everything else', s.other, true));
  others.push(...(s.top ?? []).map((t) => row(`+top ${t.name}`, t.name, t, true, { nested: true })));
  const title = s.tabs.some((t) => t.sims?.length) ? 'By tab, with its simulators' : 'By tab';
  return own.length ? [{ title, rows: tabs }, { title: 'Not from a tab', rows: others }] : [{ title, rows: [...tabs, ...others] }];
}
