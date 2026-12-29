import { reviewsOf, subsOf, topLevel } from '../acp-subagents';
import { AgentDto, WorkspaceDto } from '../api.service';
import { formatElapsed } from '../elapsed';
import { ago } from '../notifications.service';
import { isRunning } from '../rail';
import { commandState, limitWaitMs, tabStatusLabel } from '../status';
import { stripItems } from '../strip';
import { LOCAL } from '../transport-routing';
import type { TicketAt } from './open-tickets.service';
import type { Asked } from './questions';

export type RowState = 'quiet' | 'working' | 'done' | 'idle';

/** One tab of the workspace: an agent, with the ticket it is on and that one's reviewer. */
export interface WorkRow {
  key: string;
  ws: WorkspaceDto;
  agent: AgentDto;
  ticket: TicketAt | null;
  state: RowState;
  title: string;
  /** What it did last, else its status in words. */
  line: string;
  /** "3:05" at work, "quiet 9m", "2m ago" done; empty when unknown. */
  time: string;
  sinceMs: number | null;
  /** The lead's id, for a teammate. */
  under: string | null;
}

/** Something that waits for the owner. */
export interface NeedCard {
  key: string;
  ws: WorkspaceDto;
  agent: AgentDto | null;
  ticket: TicketAt | null;
  title: string;
  sinceMs: number | null;
  ask:
    | { kind: 'question'; asked: Asked; more: number }
    /** The ticket waits for the owner's approve, which merges it. */
    | { kind: 'merge' }
    /** What it asks is only in its tab. */
    | { kind: 'open'; line: string };
}

export interface Group {
  ws: WorkspaceDto;
  rows: WorkRow[];
  idle: WorkRow[];
  counts: { quiet: number; working: number; done: number };
}

export interface SidebarModel {
  needs: NeedCard[];
  groups: Group[];
}

export interface SidebarContext {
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

/** Names one finish of a ticket: merged again later, it shows again. */
export const clearedKey = ({ connection, t }: TicketAt): string => `${connection}:${t.workspaceId}:${t.id}:${t.sinceMs}`;

/** Groups keep the order given: what an agent does never moves a workspace. */
export function buildSidebar(workspaces: WorkspaceDto[], tickets: TicketAt[], asked: Asked[], cleared: ReadonlySet<string>, ctx: SidebarContext): SidebarModel {
  const parts = workspaces.map((ws) => {
    const here = <T extends { connection: string }>(l: T[], id: (x: T) => string) => l.filter((x) => x.connection === (ws.connectionId ?? LOCAL) && id(x) === ws.id);
    return buildGroup(ws, here(tickets, (x) => x.t.workspaceId), here(asked, (x) => x.q.workspaceId), cleared, ctx);
  });
  return {
    needs: parts.flatMap((p) => p.needs).sort((a, b) => (a.sinceMs ?? Infinity) - (b.sinceMs ?? Infinity) || 0),
    groups: parts.map((p) => p.group),
  };
}

function buildGroup(ws: WorkspaceDto, tickets: TicketAt[], asked: Asked[], cleared: ReadonlySet<string>, ctx: SidebarContext): { needs: NeedCard[]; group: Group } {
  const agents = new Map(ws.agents.map((a) => [a.id, a]));
  const agentOf = (id: string | null | undefined) => (id ? (agents.get(id) ?? null) : null);
  // At work before finished: an agent may have done an earlier ticket too.
  const byAgent = new Map<string, TicketAt>();
  for (const x of [...tickets].sort((a, b) => Number(a.t.state !== 'done') - Number(b.t.state !== 'done')))
    for (const id of [x.t.agentId, x.t.reviewerId]) if (id) byAgent.set(id, x);
  const ticketOf = (a: AgentDto): TicketAt | null => byAgent.get(a.id) ?? (a.reviewOf ? (byAgent.get(a.reviewOf) ?? null) : null);

  const tabs = tabsOf(ws, ctx);
  const shown = new Set(tabs.map((t) => t.agent.id));
  const needs: NeedCard[] = [];
  const heldAgents = new Set<string>();
  const heldTickets = new Set<TicketAt>();
  const need = (key: string, agent: AgentDto | null, ticket: TicketAt | null, title: string, sinceMs: number | null, ask: NeedCard['ask']) => {
    needs.push({ key, ws, agent, ticket, title: ticket?.t.title ?? title, sinceMs, ask });
    if (agent) heldAgents.add(agent.id);
    if (ticket) heldTickets.add(ticket);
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
  for (const { agent } of tabs)
    if (agent.status === 'needs_you' && !heldAgents.has(agent.id)) need(`open:${agent.id}`, agent, ticketOf(agent), agent.name, agent.statusChangedMs ?? null, { kind: 'open', line: ctx.reason(agent) ?? tabStatusLabel(agent) });

  const rows: WorkRow[] = [];
  const listed = new Set<TicketAt>();
  // Only what the workspace itself lists: a ticket whose tab is gone has no row.
  for (const { agent, under } of tabs) {
    if (agent.planOf) continue;
    const x = ticketOf(agent);
    if (!x) {
      if (!heldAgents.has(agent.id)) rows.push(agentRow(ws, agent, under, ctx));
      continue;
    }
    if (heldTickets.has(x) || listed.has(x)) continue;
    listed.add(x);
    const lead = x.t.agentId && shown.has(x.t.agentId) ? agentOf(x.t.agentId) : null;
    rows.push(ticketRow(ws, x, lead ?? agent, agentOf(x.t.reviewerId), cleared, ctx));
  }

  const of = (s: RowState) => rows.filter((r) => r.state === s);
  const oldest = (a: WorkRow, b: WorkRow) => (a.sinceMs ?? Infinity) - (b.sinceMs ?? Infinity) || 0;
  const newest = (a: WorkRow, b: WorkRow) => (b.sinceMs ?? 0) - (a.sinceMs ?? 0);
  const [quiet, working, done] = [of('quiet').sort(oldest), of('working').sort(oldest), of('done').sort(newest)];
  return { needs, group: { ws, rows: [...quiet, ...working, ...done], idle: of('idle'), counts: { quiet: quiet.length, working: working.length, done: done.length } } };
}

/** As the workspace's own sidebar lists them: agents, each followed by its team, then terminals; planning chats last. */
function tabsOf(ws: WorkspaceDto, ctx: SidebarContext): { agent: AgentDto; under: string | null }[] {
  const tops = stripItems(topLevel(ws.agents), ws.groups ?? []).flatMap((i) => i.members.map((m) => m.a as AgentDto));
  const tabs = tops.flatMap((a) => [
    { agent: a, under: null },
    ...subsOf(ws.agents, a.id).filter((s) => ctx.tabOpen(s)).map((s) => ({ agent: s, under: a.id })),
    ...reviewsOf(ws.agents, a.id).map((s) => ({ agent: s, under: a.id })),
  ]);
  return [...tabs, ...ws.agents.filter((a) => a.planOf).map((agent) => ({ agent, under: null }))];
}

/** "Bash cd /x && cargo test" is "cargo test"; a tool goes by its name and a file by its own. */
function lastDid(id: string, ctx: SidebarContext): string | undefined {
  return ctx.lastActions
    .get(id)
    ?.replace(/^Bash (?:cd (?:"[^"]*"|'[^']*'|[^\s;&]+)\s*(?:&&|;)\s*)?(?=\S)/, '')
    .replace(/^mcp__.+?__([\w-]+)/, (_, tool: string) => tool.replace(/[_-]+/g, ' ').trim())
    .replace(/^(Read|Edit|Write|MultiEdit|NotebookEdit) \/.*\/(?=[^/]+$)/, '$1 ');
}

function agentRow(ws: WorkspaceDto, agent: AgentDto, under: string | null, ctx: SidebarContext): WorkRow {
  const quiet = ctx.quiet(agent);
  const state: RowState = quiet ? 'quiet' : isRunning(agent) ? 'working' : agent.status === 'done' ? 'done' : 'idle';
  const words = tabStatusLabel(agent);
  const did = lastDid(agent.id, ctx) ?? words;
  const since = agent.statusChangedMs ?? null;
  const row = { key: `a:${agent.id}`, ws, agent, ticket: null, state, title: agent.name, sinceMs: since, under };
  switch (state) {
    case 'quiet':
      return { ...row, line: did, time: `quiet ${quiet}` };
    case 'working': {
      const command = commandState(agent) === 'running' && since !== null ? formatElapsed(ctx.now - since) : null;
      return { ...row, line: limitWaitMs(agent) === null ? did : words, time: command ?? ctx.elapsed(agent) ?? '' };
    }
    case 'done':
      return { ...row, line: did, time: finished(since, ctx.now) };
    default:
      return { ...row, line: agent.status === 'stopped' ? words : did, time: since === null ? '' : ago(since, ctx.now) };
  }
}

function ticketRow(ws: WorkspaceDto, x: TicketAt, agent: AgentDto, reviewer: AgentDto | null, cleared: ReadonlySet<string>, ctx: SidebarContext): WorkRow {
  const { t } = x;
  const own = agentRow(ws, agent, null, ctx);
  const row: WorkRow = {
    key: `t:${ws.id}:${t.id}`, ws, agent, ticket: x, state: 'working', title: t.title, sinceMs: t.sinceMs, under: null,
    line: own.line, time: (own.state === 'working' && own.time) || formatElapsed(ctx.now - t.sinceMs),
  };
  if (t.state === 'done') {
    // Asked for something more since.
    if (own.state === 'working' || own.state === 'quiet') return { ...row, state: own.state, time: own.time };
    // An epic counts its merged sub-tasks itself.
    if (t.parentId !== null || cleared.has(clearedKey(x))) return { ...row, state: 'idle', line: own.line, time: own.time };
    return { ...row, state: 'done', line: t.nothingToDo ? 'Nothing to do' : 'Merged', time: finished(t.sinceMs, ctx.now) };
  }
  if (t.state === 'blocked') return { ...row, state: 'quiet', line: 'Blocked', time: ago(t.sinceMs, ctx.now) };
  if (t.state === 'review') {
    if (!reviewer) return { ...row, line: t.subStatus === 'reviewing' ? 'Waiting for a reviewer' : capital(t.subStatus ?? 'In review') };
    const quiet = ctx.quiet(reviewer);
    const line = `Reviewer: ${lastDid(reviewer.id, ctx) ?? tabStatusLabel(reviewer).toLowerCase()}`;
    return quiet ? { ...row, state: 'quiet', line, time: `quiet ${quiet}` } : { ...row, line };
  }
  const line = t.kind === 'epic' && t.subtasks ? `${t.subtasksMerged} of ${t.subtasks} merged` : row.line;
  if (own.state === 'quiet') return { ...row, state: 'quiet', line, time: own.time };
  // Nobody is on it.
  if (agent.status === 'stopped' || agent.status === 'error') return { ...row, state: 'quiet', line: tabStatusLabel(agent), time: ago(t.sinceMs, ctx.now) };
  return { ...row, line };
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

function finished(since: number | null, now: number): string {
  const age = since === null ? '' : ago(since, now);
  return age && age !== 'now' ? `${age} ago` : age;
}

/** The open agent stays among the finished ones after it was looked at. `was` is its row while it was listed. */
export function keepFinished(m: SidebarModel, was: WorkRow | null, now: number): SidebarModel {
  if (!was) return m;
  return {
    ...m,
    groups: m.groups.map((g) => {
      const seen = g.idle.find((r) => r.key === was.key);
      if (!seen || seen.agent.status !== 'idle') return g;
      const sinceMs = was.state === 'done' ? was.sinceMs : seen.sinceMs;
      const row: WorkRow = { ...seen, state: 'done', agent: { ...seen.agent, status: 'done' }, line: was.state === 'done' ? was.line : seen.line, sinceMs, time: finished(sinceMs, now) };
      const at = g.rows.findIndex((r) => r.state === 'done' && (r.sinceMs ?? 0) < (sinceMs ?? 0));
      return {
        ...g,
        rows: at < 0 ? [...g.rows, row] : [...g.rows.slice(0, at), row, ...g.rows.slice(at)],
        idle: g.idle.filter((r) => r !== seen),
        counts: { ...g.counts, done: g.counts.done + 1 },
      };
    }),
  };
}

export const finishKey = (r: WorkRow): string => `${r.key}:${r.sinceMs}`;

/** Finished work the owner has done with, by `finishKey`: it joins the idle ones. */
export function takeOff(m: SidebarModel, off: ReadonlySet<string>): SidebarModel {
  if (!off.size) return m;
  const gone = (r: WorkRow) => r.state === 'done' && off.has(finishKey(r));
  return {
    ...m,
    groups: m.groups.map((g) => {
      const n = g.rows.filter(gone);
      if (!n.length) return g;
      return { ...g, rows: g.rows.filter((r) => !gone(r)), idle: [...n.map((r) => ({ ...r, state: 'idle' as const })), ...g.idle], counts: { ...g.counts, done: g.counts.done - n.length } };
    }),
  };
}

/** Folded or idle, everything can be found. A workspace's name finds all it has. */
export function search(m: SidebarModel, text: string): SidebarModel {
  const q = text.trim().toLowerCase();
  if (!q) return m;
  const has = (...words: (string | null | undefined)[]) => words.some((w) => w?.toLowerCase().includes(q));
  const hit = (r: WorkRow | NeedCard) => has(r.ws.name, r.title, r.agent?.name, r.ticket?.t.label, 'ask' in r && r.ask.kind === 'question' ? r.ask.asked.q.from : null);
  return {
    needs: m.needs.filter(hit),
    groups: m.groups
      .map((g) => ({ ...g, rows: g.rows.filter(hit), idle: g.idle.filter(hit) }))
      .filter((g) => g.rows.length || g.idle.length || has(g.ws.name)),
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

/** What to show under the pointer: nothing changes places, folds by itself or goes to the idle ones. */
export function hold(shown: Shown, next: Shown, byHand: Readonly<Record<string, boolean>>): Shown {
  return {
    needs: keepOrder(shown.needs, next.needs),
    groups: next.groups.map((g) => {
      const was = shown.groups.find((s) => s.ws.id === g.ws.id);
      if (!was) return g;
      const listed = new Set(was.rows.map((r) => r.key));
      const stays = g.idle.filter((r) => listed.has(r.key));
      return {
        ...g,
        rows: keepOrder(was.rows, [...g.rows, ...stays]),
        idle: keepOrder(was.idle, g.idle.filter((r) => !listed.has(r.key))),
        folded: byHand[g.ws.id] ?? was.folded,
      };
    }),
  };
}
