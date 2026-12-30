import type { AcpSubagentDto, AgentDto } from './api.service';
import { Job, jobOf } from './mate/job';
import { Look, lookOf } from './mate/looks';

/** A closed subagent tab, kept as a chip on its lead so it can be reopened. */
export interface SubChip {
  id: string;
  name: string;
  job: Job;
  look: Look;
  running: boolean;
  needsYou: boolean;
}

/**
 * Agents that are tabs of their own: not an hmux-owned subagent of a tab that
 * is still here, and never a ticket's planning chat (it lives in the ticket).
 */
export function topLevel(agents: AgentDto[]): AgentDto[] {
  const ids = new Set(agents.map((a) => a.id));
  return agents.filter((a) => !a.planOf && !(a.parentId && ids.has(a.parentId)) && !(a.reviewOf && ids.has(a.reviewOf)));
}

/**
 * The agents a workspace's status speaks for: subagents of a lead that is
 * still here are left out (the lead runs while they do), unless one needs you.
 */
export function statusAgents(agents: AgentDto[]): AgentDto[] {
  const ids = new Set(agents.map((a) => a.id));
  return agents.filter((a) => a.status === 'needs_you' || !(a.parentId && ids.has(a.parentId)));
}

/** The ticket reviewer tabs attached to `leadId`: always open, never subagents. */
export function reviewsOf(agents: AgentDto[], leadId: string): AgentDto[] {
  return agents.filter((a) => a.reviewOf === leadId);
}

export type ReviewMark = 'needs_you' | 'working' | 'done';

/** What the reviewers of `leadId` are doing, most urgent first; null when none is at work or just finished. */
export function reviewMark(agents: AgentDto[], leadId: string): ReviewMark | null {
  const on = new Set(reviewsOf(agents, leadId).map((a) => a.status));
  return on.has('needs_you') ? 'needs_you' : on.has('running') ? 'working' : on.has('done') ? 'done' : null;
}

/** The subagents of `leadId`, in list order. */
export function subsOf(agents: AgentDto[], leadId: string): AgentDto[] {
  return agents.filter((a) => a.parentId === leadId);
}

/** Every agent in tab order: each lead followed by its subagents. */
export function orderTabs(agents: AgentDto[]): AgentDto[] {
  return topLevel(agents).flatMap((a) => [a, ...subsOf(agents, a.id), ...reviewsOf(agents, a.id)]);
}

/**
 * Where selecting `id` lands. A plain subagent has no tab: it goes to its
 * lead, and so does one not listed yet (it may be one). Teammates, reviewers
 * and a subagent whose lead is gone stay as they are.
 */
export function landing(id: string, agents: AgentDto[], subs: AcpSubagentDto[]): string {
  const lead = agents.find((a) => a.id === id)?.parentId;
  if (!lead || !agents.some((a) => a.id === lead)) return id;
  return subs.find((s) => s.id === id)?.teammate ? id : lead;
}

/** A teammate that is still on the team shows as a tab (an ended one is a chip). */
export function isTeammateTab(s: AcpSubagentDto): boolean {
  return s.teammate && !s.ended;
}

/** Chips for the subagents whose tab is not open, leaving out ones hmux tidied away. */
export function chipsFor(subs: AcpSubagentDto[], open: ReadonlySet<string>): SubChip[] {
  return subs.filter((s) => !open.has(s.id) && !s.tidied).map((s) => ({ id: s.id, name: s.name, job: jobOf({ name: s.name, job: s.agent?.job }), look: lookOf({ name: s.name, look: s.agent?.look }), running: s.running, needsYou: s.needsYou }));
}
