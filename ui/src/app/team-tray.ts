import type { AgentDto, TeammateDto } from './api.service';

export interface TrayDot {
  color: string | null | undefined;
  status: string;
}

export interface TrayState {
  /** The agent leads a team (has teammates). */
  team: boolean;
  /** Teammate tabs to render: all of them when open, none when collapsed. */
  visible: TeammateDto[];
  /** Collapsed: one mini dot per teammate. */
  dots: TrayDot[];
  /** The most urgent badge for a collapsed tray (the lead needs you). */
  badge: 'needs_you' | null;
}

export function trayState(agent: AgentDto, collapsed: boolean): TrayState {
  const all = agent.teammates ?? [];
  if (all.length === 0) return { team: false, visible: [], dots: [], badge: null };
  return {
    team: true,
    visible: collapsed ? [] : all,
    dots: collapsed ? all.map((t) => ({ color: t.color, status: t.status })) : [],
    badge: agent.status === 'needs_you' ? 'needs_you' : null,
  };
}

/**
 * The next pane to show from `current` (`null` = the lead): lead → each
 * teammate in order → lead, or the reverse for `dir` -1. A vanished current
 * pane counts as the lead.
 */
export function nextTarget(agent: AgentDto, current: string | null, dir: 1 | -1): string | null {
  const order: (string | null)[] = [null, ...(agent.teammates ?? []).map((t) => t.paneId)];
  const i = Math.max(0, order.indexOf(current));
  return order[(i + dir + order.length) % order.length];
}

const KEY = 'hmux.teamCollapsed';
type Store = Pick<Storage, 'getItem' | 'setItem'>;

function read(st: Store): string[] {
  try {
    const v: unknown = JSON.parse(st.getItem(KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

export function isCollapsed(leadId: string, st: Store = localStorage): boolean {
  return read(st).includes(leadId);
}

export function setCollapsed(leadId: string, collapsed: boolean, st: Store = localStorage): void {
  const rest = read(st).filter((id) => id !== leadId);
  try {
    st.setItem(KEY, JSON.stringify(collapsed ? [...rest, leadId] : rest));
  } catch {
    /* storage unavailable: collapse just isn't remembered */
  }
}

const COLORS: Record<string, string> = {
  blue: '#5b8def',
  green: '#4cc38a',
  red: '#ef6a5b',
  yellow: '#e5b93c',
  purple: '#a78bfa',
  orange: '#f0914d',
  pink: '#ef7bb6',
  cyan: '#4cc3d6',
};

/** Claude's member colour name → a tab dot colour (grey when unknown). */
export function mateColor(name: string | null | undefined): string {
  return (name && COLORS[name.toLowerCase()]) || '#8a8a93';
}
