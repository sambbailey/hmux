import type { AcpSubagentDto, AgentDto } from './api.service';

/** A closed subagent tab, kept as a chip on its lead so it can be reopened. */
export interface SubChip {
  id: string;
  name: string;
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

/** Tab dot colours for team members, by position. */
const MEMBER_COLORS = ['#e5a04b', '#5aa9e6', '#7bc47f', '#c586e0', '#e5707a', '#4fc4c4'];

export function memberColor(index: number): string {
  return MEMBER_COLORS[((index % MEMBER_COLORS.length) + MEMBER_COLORS.length) % MEMBER_COLORS.length];
}

/** A teammate that is still on the team shows as a tab (an ended one is a chip). */
export function isTeammateTab(s: AcpSubagentDto): boolean {
  return s.teammate && !s.ended;
}

/** Chips for the subagents whose tab is not open, leaving out ones hmux tidied away. */
export function chipsFor(subs: AcpSubagentDto[], open: ReadonlySet<string>): SubChip[] {
  return subs.filter((s) => !open.has(s.id) && !s.tidied).map((s) => ({ id: s.id, name: s.name, running: s.running, needsYou: s.needsYou }));
}
