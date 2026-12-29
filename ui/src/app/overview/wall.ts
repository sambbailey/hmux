import { reviewsOf, subsOf, topLevel } from '../acp-subagents';
import { AgentDto, WorkspaceDto } from '../api.service';
import { formatElapsed } from '../elapsed';
import { ago } from '../notifications.service';
import { isRunning } from '../rail';
import { commandState, limitWaitMs, tabStatusLabel } from '../status';
import { stripItems } from '../strip';
import type { Asked } from './wall-questions';

export type WallFilter = 'all' | 'needs_you' | 'quiet' | 'working' | 'done';

export interface WallRow {
  agent: AgentDto;
  state: Exclude<WallFilter, 'all'> | 'idle';
  /** What it did last, else its status in words. */
  line: string;
  /** "3:05" at work, "quiet 9m", "4m" waiting, "2m ago" done; empty when unknown. */
  time: string;
  /** The lead's id, for a teammate or reviewer. */
  under: string | null;
  /** What it, or a plain subagent of it, asks; the longest-waiting first. */
  asks?: Asked[];
}

export interface WallBox {
  ws: WorkspaceDto;
  rows: WallRow[];
  /** Its tickets' questions: each has a row of its own. */
  tickets?: Asked[];
}

export interface WallContext {
  now: number;
  lastActions: ReadonlyMap<string, string>;
  /** How long it has worked ("3:05"). */
  elapsed(a: AgentDto): string | null;
  /** How long a quiet one has been silent ("9m"); null unless quiet. */
  quiet(a: AgentDto): string | null;
  /** Why it needs you, when known. */
  reason(a: AgentDto): string | null;
  /** A subagent with a tab of its own (a teammate whose tab is open). */
  tabOpen(a: AgentDto): boolean;
}

/** One box per workspace, in the order given: what an agent does never moves one. */
export function wallBoxes(workspaces: WorkspaceDto[], ctx: WallContext): WallBox[] {
  return workspaces.map((ws) => ({ ws, rows: rowsOf(ws, ctx) }));
}

/** As the sidebar lists them: agents, each followed by its team, then terminals. A planning chat only while it needs you. */
function rowsOf(ws: WorkspaceDto, ctx: WallContext): WallRow[] {
  const tops = stripItems(topLevel(ws.agents), ws.groups ?? [], true).flatMap((i) => i.members.map((m) => m.a as AgentDto));
  const tabs = tops.flatMap((a) => [
    rowOf(a, null, ctx),
    ...subsOf(ws.agents, a.id).filter((s) => ctx.tabOpen(s)).map((s) => rowOf(s, a.id, ctx)),
    ...reviewsOf(ws.agents, a.id).map((s) => rowOf(s, a.id, ctx)),
  ]);
  const plans = ws.agents.filter((a) => a.planOf && a.status === 'needs_you').map((a) => rowOf(a, null, ctx));
  return [...tabs, ...plans];
}

function rowOf(agent: AgentDto, under: string | null, ctx: WallContext): WallRow {
  const quiet = ctx.quiet(agent);
  const state = agent.status === 'needs_you' ? 'needs_you' : quiet ? 'quiet' : isRunning(agent) ? 'working' : agent.status === 'done' ? 'done' : 'idle';
  const words = tabStatusLabel(agent);
  const did = ctx.lastActions.get(agent.id) ?? words;
  const since = agent.statusChangedMs;
  const age = since == null ? '' : ago(since, ctx.now);
  switch (state) {
    case 'needs_you':
      return { agent, under, state, line: ctx.reason(agent) ?? words, time: age };
    case 'quiet':
      return { agent, under, state, line: did, time: `quiet ${quiet}` };
    case 'working': {
      const command = commandState(agent) === 'running' && since != null ? formatElapsed(ctx.now - since) : null;
      return { agent, under, state, line: limitWaitMs(agent) === null ? did : words, time: command ?? ctx.elapsed(agent) ?? '' };
    }
    case 'done':
      return { agent, under, state, line: did, time: age && age !== 'now' ? `${age} ago` : age };
    default:
      return { agent, under, state, line: agent.status === 'stopped' ? words : did, time: age };
  }
}

export function wallCounts(boxes: WallBox[]): Record<WallFilter, number> {
  const rows = boxes.flatMap((b) => b.rows);
  const of = (s: WallRow['state']) => rows.filter((r) => r.state === s).length;
  const tickets = boxes.reduce((n, b) => n + (b.tickets?.length ?? 0), 0);
  return { all: rows.length + tickets, needs_you: of('needs_you') + tickets, quiet: of('quiet'), working: of('working'), done: of('done') };
}

/** From the window's width, not the wall's: opening the side panel moves nothing. */
export function columnsFor(windowWidth: number): 1 | 2 | 3 {
  return windowWidth >= 1200 ? 3 : windowWidth >= 640 ? 2 : 1;
}

/** Box i goes to column i % columns. */
export function deal<T>(boxes: T[], columns: number): T[][] {
  return Array.from({ length: columns }, (_, c) => boxes.filter((_, i) => i % columns === c));
}

/** `text` in the workspace's name keeps all its rows. */
export function matches(row: WallRow, box: WallBox, filter: WallFilter, text: string): boolean {
  if (filter !== 'all' && row.state !== filter) return false;
  const t = text.trim().toLowerCase();
  return !t || row.agent.name.toLowerCase().includes(t) || box.ws.name.toLowerCase().includes(t);
}

export function ticketMatches(a: Asked, box: WallBox, filter: WallFilter, text: string): boolean {
  if (filter !== 'all' && filter !== 'needs_you') return false;
  const t = text.trim().toLowerCase();
  const title = a.q.kind === 'ticket' ? (a.q.ticketTitle ?? '') : '';
  return !t || `${a.q.from} ${title}`.toLowerCase().includes(t) || box.ws.name.toLowerCase().includes(t);
}
