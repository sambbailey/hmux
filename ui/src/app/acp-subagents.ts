import type { AcpSubagentDto, AgentDto } from './api.service';

/** A closed subagent tab, kept as a chip on its lead so it can be reopened. */
export interface SubChip {
  id: string;
  name: string;
  running: boolean;
  needsYou: boolean;
}

/** Agents that are tabs of their own: not an hmux-owned subagent of a tab that is still here. */
export function topLevel(agents: AgentDto[]): AgentDto[] {
  const ids = new Set(agents.map((a) => a.id));
  return agents.filter((a) => !a.parentId || !ids.has(a.parentId));
}

/** The subagents of `leadId`, in list order. */
export function subsOf(agents: AgentDto[], leadId: string): AgentDto[] {
  return agents.filter((a) => a.parentId === leadId);
}

/** Every agent in tab order: each lead followed by its subagents. */
export function orderTabs(agents: AgentDto[]): AgentDto[] {
  return topLevel(agents).flatMap((a) => [a, ...subsOf(agents, a.id)]);
}

/** Chips for the subagents whose tab is not open. */
export function chipsFor(subs: AcpSubagentDto[], open: ReadonlySet<string>): SubChip[] {
  return subs.filter((s) => !open.has(s.id)).map((s) => ({ id: s.id, name: s.name, running: s.running, needsYou: s.needsYou }));
}
