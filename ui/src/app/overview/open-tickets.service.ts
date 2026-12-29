import { computed, Injectable } from '@angular/core';
import { MachineLists } from './machine-lists';

/** A ticket at work, waiting, or merged in the last day (`open_tickets`). */
export interface OpenTicket {
  workspaceId: string;
  id: number;
  /** "T-90", or "T-90.1" for a sub-task. */
  label: string;
  title: string;
  kind: 'task' | 'epic';
  parentId: number | null;
  state: 'in_progress' | 'blocked' | 'review' | 'done';
  subStatus: string | null;
  progress: string | null;
  reviewVerdict: 'pass' | 'gave_up' | 'failed' | null;
  /** Why the last approve's merge failed. */
  lastError: string | null;
  /** Only the owner's approve is missing. */
  waitsForOwner: boolean;
  /** Done without a merge. */
  nothingToDo: boolean;
  agentId: string | null;
  reviewerId: string | null;
  branch: string | null;
  baseBranch: string | null;
  /** Files, additions, deletions; only while it waits for the owner. */
  diffStat: [number, number, number] | null;
  subtasks: number;
  subtasksMerged: number;
  /** When it entered this state. */
  sinceMs: number;
  activeMs: number | null;
}

/** A ticket and the machine it is on. */
export interface TicketAt {
  connection: string;
  t: OpenTicket;
}

/** Every workspace's tickets, here and on each connected remote. */
@Injectable({ providedIn: 'root' })
export class OpenTicketsService extends MachineLists<OpenTicket> {
  readonly tickets = computed<TicketAt[]>(() => {
    const lists = this.lists();
    return this.up().flatMap((connection) => (lists[connection] ?? []).map((t) => ({ connection, t })));
  });

  constructor() {
    // Not acp-state: it fires all the time, and a look can run git.
    super('open_tickets', ['board-changed']);
  }

  refresh(): void {
    this.soon();
  }

  /** Finished agents the owner has done with. An older hmux does not know the call. */
  async markViewed(agents: { connection: string; id: string }[]): Promise<void> {
    const by = new Map<string, string[]>();
    for (const a of agents) by.set(a.connection, [...(by.get(a.connection) ?? []), a.id]);
    await Promise.allSettled([...by].map(([connectionId, agentIds]) => this.router.call('mark_agents_viewed', { connectionId, agentIds })));
  }
}
