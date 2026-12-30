import { reviewsOf, subsOf, topLevel } from '../acp-subagents';
import { AgentDto, isSim, SimTabDto, WorkspaceDto } from '../api.service';
import type { MachineCounts } from '../machine-head.component';
import { isRunning } from '../rail';
import { limitWaitMs, tabStatusLabel, checksOf, checksTab } from '../status';
import { Section, sectionOf, stripItems } from '../strip';
import { LOCAL } from '../transport-routing';
import { formatWhen } from '../usage';
import { plannerOf } from '../board/planning';
import { NEW_TICKET } from '../board/ticket-tabs.service';
import type { TicketAt } from './open-tickets.service';
import type { Asked } from './questions';

export type RowState = 'quiet' | 'working' | 'done' | 'idle';

/** One tab of the workspace, as its own sidebar lists it. */
export interface WorkRow {
  key: string;
  ws: WorkspaceDto;
  /** null: a ticket's or a simulator's tab. */
  agent: AgentDto | null;
  sim: SimTabDto | null;
  /** Of an open ticket tab. */
  ticketTab: number | null;
  /** The ticket the agent is on: found by it too. */
  ticket: TicketAt | null;
  state: RowState;
  title: string;
  /** What its tab says at the right: "3:05", "quiet 9m", when a limit lifts. */
  time: string;
  /** The lead's id, for a teammate or a reviewer. */
  under: string | null;
  /** The split group it is in. */
  split: string | null;
  section: Section;
}

/** Something that waits for the owner. */
export interface NeedCard {
  key: string;
  ws: WorkspaceDto;
  agent: AgentDto | null;
  ticket: TicketAt | null;
  title: string;
  sinceMs: number | null;
  /** The linked remote it is on. */
  machine?: string;
  ask:
    | { kind: 'question'; asked: Asked; more: number }
    /** The ticket waits for the owner's approve, which merges it. */
    | { kind: 'merge' }
    /** What it asks is only in its tab. */
    | { kind: 'open'; line: string };
}

/** A linked workspace's tabs on the remote, listed under the Mac's. */
export interface TwinGroup {
  ws: WorkspaceDto;
  /** The remote's name. */
  name: string;
  offline: boolean;
  rows: WorkRow[];
  counts: MachineCounts;
}

export interface Group {
  ws: WorkspaceDto;
  rows: WorkRow[];
  /** Of a linked pair: both machines'. */
  counts: MachineCounts;
  twin?: TwinGroup;
}

/** A group's tabs as listed and counted by ⌘N: the Mac's first, then the remote's. */
export function allRows(g: Group): WorkRow[] {
  return g.twin ? [...g.rows, ...g.twin.rows] : g.rows;
}

export interface SidebarModel {
  needs: NeedCard[];
  groups: Group[];
}

export interface SidebarContext {
  now: number;
  /** How long it has worked ("3:05"). */
  elapsed(a: AgentDto): string | null;
  /** How long a quiet one has been silent ("9m"); null unless quiet. */
  quiet(a: AgentDto): string | null;
  /** Why it needs you, when known. */
  reason(a: AgentDto): string | null;
  /** A subagent with a tab of its own (a teammate whose tab is open). */
  tabOpen(a: AgentDto): boolean;
  sims(ws: WorkspaceDto): SimTabDto[];
  /** A linked workspace's remote side; its own workspace is then not listed. */
  twinOf?(ws: WorkspaceDto): { ws: WorkspaceDto; name: string; offline: boolean } | null;
  /** The open ticket tabs; `name` is null when only the number is known. */
  ticketTabs(ws: WorkspaceDto): { id: number; name: string | null; label?: string }[];
}

/** Groups keep the order given: what an agent does never moves a workspace. */
export function buildSidebar(workspaces: WorkspaceDto[], tickets: TicketAt[], asked: Asked[], ctx: SidebarContext): SidebarModel {
  const build = (ws: WorkspaceDto) => {
    const here = <T extends { connection: string }>(l: T[], id: (x: T) => string) => l.filter((x) => x.connection === (ws.connectionId ?? LOCAL) && id(x) === ws.id);
    return buildGroup(ws, here(tickets, (x) => x.t.workspaceId), here(asked, (x) => x.q.workspaceId), ctx);
  };
  const twins = new Set(workspaces.flatMap((ws) => ctx.twinOf?.(ws)?.ws.id ?? []));
  const parts = workspaces.filter((ws) => !twins.has(ws.id)).map((ws) => {
    const own = build(ws);
    const twin = ctx.twinOf?.(ws);
    if (!twin) return own;
    const far = build(twin.ws);
    // Away, nothing of it is known to go on or to ask.
    const rows = twin.offline ? far.group.rows.map((r) => ({ ...r, state: 'idle' as const, time: '' })) : far.group.rows;
    const needs = twin.offline ? [] : far.needs.map((c) => ({ ...c, machine: twin.name }));
    const counts = twin.offline ? { needs: 0, quiet: 0, working: 0, done: 0 } : far.group.counts;
    const sum = (k: keyof MachineCounts) => own.group.counts[k] + counts[k];
    return {
      needs: [...own.needs, ...needs],
      group: {
        ...own.group,
        counts: { needs: sum('needs'), quiet: sum('quiet'), working: sum('working'), done: sum('done') },
        twin: { ...twin, rows, counts },
      },
    };
  });
  return {
    needs: parts.flatMap((p) => p.needs).sort((a, b) => (a.sinceMs ?? Infinity) - (b.sinceMs ?? Infinity) || 0),
    groups: parts.map((p) => p.group),
  };
}

function buildGroup(ws: WorkspaceDto, tickets: TicketAt[], asked: Asked[], ctx: SidebarContext): { needs: NeedCard[]; group: Group } {
  const agents = new Map(ws.agents.map((a) => [a.id, a]));
  const agentOf = (id: string | null | undefined) => (id ? (agents.get(id) ?? null) : null);
  // At work before finished: an agent may have done an earlier ticket too.
  const byAgent = new Map<string, TicketAt>();
  for (const x of [...tickets].sort((a, b) => Number(a.t.state !== 'done') - Number(b.t.state !== 'done')))
    for (const id of [x.t.agentId, x.t.reviewerId]) if (id) byAgent.set(id, x);
  const ticketOf = (a: AgentDto): TicketAt | null => byAgent.get(a.id) ?? (a.reviewOf ? (byAgent.get(a.reviewOf) ?? null) : null);

  const rows = rowsOf(ws, ticketOf, tickets, ctx);
  const shown = new Set(rows.flatMap((r) => (r.agent ? [r.agent.id] : [])));
  const needs: NeedCard[] = [];
  const heldAgents = new Set<string>();
  const need = (key: string, agent: AgentDto | null, ticket: TicketAt | null, title: string, sinceMs: number | null, ask: NeedCard['ask']) => {
    needs.push({ key, ws, agent, ticket, title: ticket?.t.title ?? title, sinceMs, ask });
    if (agent) heldAgents.add(agent.id);
  };

  const cards = new Map<AgentDto, Asked[]>();
  for (const x of asked) {
    const from = agentOf(x.q.agentId);
    if (x.q.kind === 'ticket') {
      const id = x.q.ticketId;
      const ticket = tickets.find((k) => k.t.id === id) ?? null;
      need(`${x.connection}:${x.q.key}`, from, ticket, x.q.ticketTitle || x.q.from, x.q.askedMs, { kind: 'question', asked: x, more: 0 });
      continue;
    }
    // A plain subagent has no tab of its own: its lead speaks for it.
    const who = from && !shown.has(from.id) ? (agentOf(from.parentId) ?? from) : from;
    if (who) cards.set(who, [...(cards.get(who) ?? []), x]);
  }
  for (const [who, list] of cards) {
    const [first] = list;
    need(`${first.connection}:${first.q.key}`, who, ticketOf(who), who.name, first.q.askedMs, { kind: 'question', asked: first, more: list.length - 1 });
  }
  for (const x of tickets) if (x.t.waitsForOwner) need(`merge:${x.connection}:${ws.id}:${x.t.id}`, agentOf(x.t.agentId), x, '', x.t.sinceMs, { kind: 'merge' });
  // A planning chat has no tab, but it asks.
  for (const agent of [...rows.flatMap((r) => r.agent ?? []), ...ws.agents.filter((a) => a.planOf)])
    if (agent.status === 'needs_you' && !heldAgents.has(agent.id)) need(`open:${agent.id}`, agent, ticketOf(agent), agent.name, agent.statusChangedMs ?? null, { kind: 'open', line: ctx.reason(agent) ?? tabStatusLabel(agent) });

  const n = (s: RowState) => rows.filter((r) => r.state === s).length;
  return { needs, group: { ws, rows, counts: { needs: needs.length, quiet: n('quiet'), working: n('working'), done: n('done') } } };
}

/** Exactly the workspace's tabs, in their order there: chats, ticket agents, each with its team, then ticket tabs, then terminals and simulators. */
function rowsOf(ws: WorkspaceDto, ticketOf: (a: AgentDto) => TicketAt | null, tickets: TicketAt[], ctx: SidebarContext): WorkRow[] {
  const blank = { ws, agent: null, sim: null, ticketTab: null, ticket: null, state: 'idle' as const, time: '', under: null, split: null, section: 'chats' as Section };
  const agentRow = (agent: AgentDto, under: string | null = null): WorkRow => {
    const quiet = ctx.quiet(agent);
    const limit = limitWaitMs(agent);
    const checks = checksOf(agent);
    return {
      ...blank, key: `a:${agent.id}`, agent, ticket: ticketOf(agent), title: agent.name, under,
      state: quiet ? 'quiet' : isRunning(agent) ? 'working' : agent.status === 'done' ? 'done' : 'idle',
      time: checks ? checksTab(checks, ctx.now) : limit !== null ? formatWhen(limit, ctx.now) : quiet ? `quiet ${quiet}` : (ctx.elapsed(agent) ?? ''),
    };
  };
  const items = stripItems([...topLevel(ws.agents), ...ctx.sims(ws)], ws.groups ?? []);
  const rows = (section: Section) =>
    items.filter((i) => sectionOf(i) === section).flatMap((i) => i.members.flatMap(({ a }): WorkRow[] => {
      const rows = isSim(a)
        ? [{ ...blank, key: `s:${a.id}`, sim: a, title: a.name }]
        : [agentRow(a), ...[...subsOf(ws.agents, a.id).filter((s) => ctx.tabOpen(s)), ...reviewsOf(ws.agents, a.id)].map((s) => agentRow(s, a.id))];
      return rows.map((r) => ({ ...r, section, split: i.grouped ? i.key : null }));
    }));
  const open = ctx.ticketTabs(ws).map(({ id, name, label }): WorkRow => {
    const ticket = tickets.find((x) => x.t.id === id) ?? null;
    const title = name ?? ticket?.t.title;
    const num = ticket?.t.label ?? label ?? `T-${id}`;
    // Until it is at work, its tab stands for the chat that plans it.
    const planner = ticket ? null : plannerOf(ws.agents, id);
    const state = planner && isRunning(planner) ? 'working' : 'idle';
    return { ...blank, state, key: `t:${id}`, section: 'tickets', ticketTab: id, ticket, title: id === NEW_TICKET ? 'New ticket' : title ? `${num} ${title}` : num };
  });
  return [...rows('chats'), ...rows('tickets'), ...open, ...rows('terminals')];
}

/** Rows drawn together: a split's in one box, any other by itself. */
export interface Cluster {
  key: string;
  /** How many tabs the split has here; 0 for a row by itself. */
  size: number;
  rows: WorkRow[];
  /** A line above it: the tickets or the terminals start here. */
  line: boolean;
}

/** `lines` is off for a linked remote's tabs: they are one list, as in the workspace. */
export function clusters(rows: WorkRow[], lines = true): Cluster[] {
  const out: Cluster[] = [];
  for (const r of rows) {
    const last = out.at(-1);
    if (r.split && last?.key === r.split) last.rows.push(r);
    else out.push({ key: r.split ?? r.key, size: 0, rows: [r], line: lines && !!last && r.section !== last.rows[0].section });
  }
  for (const c of out) if (c.rows[0].split) c.size = numbered(c.rows).length;
  return out;
}

/** What a press on it can drag into a split: an agent's, a terminal's or a simulator's own tab. */
export function draggable(r: WorkRow): string | null {
  return r.under ? null : ((r.agent ?? r.sim)?.id ?? null);
}

/** Folded or not, everything can be found. A workspace's name finds all it has. */
export function search(m: SidebarModel, text: string): SidebarModel {
  const q = text.trim().toLowerCase();
  if (!q) return m;
  const has = (...words: (string | null | undefined)[]) => words.some((w) => w?.toLowerCase().includes(q));
  const hit = (r: WorkRow | NeedCard) => has(r.ws.name, r.title, r.agent?.name, r.ticket?.t.label, r.ticket?.t.title, 'ask' in r && r.ask.kind === 'question' ? r.ask.asked.q.from : null);
  const kept = (rows: WorkRow[], all: boolean) => (all ? rows : rows.filter(hit));
  return {
    needs: m.needs.filter(hit),
    groups: m.groups
      .map((g) => {
        const all = has(g.ws.name);
        const twin = g.twin && { ...g.twin, rows: kept(g.twin.rows, all || has(g.twin.name)) };
        return { ...g, rows: kept(g.rows, all), ...(twin ? { twin } : {}) };
      })
      .filter((g) => allRows(g).length || has(g.ws.name)),
  };
}

/** What is on screen stays where it is; what is new joins the end. */
export function keepOrder<T extends { key: string }>(shown: T[], next: T[]): T[] {
  const by = new Map(next.map((n) => [n.key, n]));
  const old = new Set(shown.map((s) => s.key));
  return [...shown.flatMap((s) => by.get(s.key) ?? []), ...next.filter((n) => !old.has(n.key))];
}

export interface ShownGroup extends Group {
  folded: boolean;
}

export interface Shown {
  needs: NeedCard[];
  groups: ShownGroup[];
}

/** What to show under the pointer: no card changes places. The rows never do. */
export function hold(shown: Shown, next: Shown): Shown {
  return { needs: keepOrder(shown.needs, next.needs), groups: next.groups };
}

/** The tabs ⌘1–9 count: as in the workspace itself, not those under another. */
export function numbered(rows: WorkRow[]): WorkRow[] {
  return rows.filter((r) => !r.under);
}
