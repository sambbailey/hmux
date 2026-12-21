import { AgentDto, TicketDto } from '../api.service';

/** The hidden planning chat for a ticket, if one is open. */
export function plannerOf(agents: readonly AgentDto[], ticketId: number): AgentDto | null {
  const key = `T-${ticketId}`;
  return agents.find((a) => a.planOf === key) ?? null;
}

/** Being planned: a Backlog ticket whose plan isn't approved yet, with a planner open. */
export function isPlanning(t: TicketDto, planner: AgentDto | null): boolean {
  return t.state === 'backlog' && !t.planApprovedMs && planner !== null;
}
