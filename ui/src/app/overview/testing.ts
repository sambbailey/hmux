import type { OpenTicket } from './open-tickets.service';

/** A ticket at work, for tests. */
export function openTicket(over: Partial<OpenTicket> & { id: number }): OpenTicket {
  return {
    workspaceId: 'w1', label: `T-${over.id}`, title: `Ticket ${over.id}`, kind: 'task', parentId: null, state: 'in_progress', subStatus: null, progress: null,
    reviewVerdict: null, lastError: null, waitsForOwner: false, nothingToDo: false, agentId: null, reviewerId: null, branch: null, baseBranch: null, diffStat: null,
    subtasks: 0, subtasksMerged: 0, sinceMs: 0, activeMs: null, ...over,
  };
}
