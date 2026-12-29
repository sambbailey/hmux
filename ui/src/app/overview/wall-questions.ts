import { signal } from '@angular/core';
import type { WorkspaceDto } from '../api.service';
import { ago } from '../notifications.service';
import { OpenQuestion, Reply } from '../open-question';
import { QuestionForm } from '../question-form';
import { WallBox } from './wall';

/** What can be done about a question in its row. */
export type Offer =
  /** `other`: a typed answer is possible too, in the panel. */
  | { kind: 'buttons'; buttons: { label: string; reply: Reply }[]; other: boolean }
  /** Too long for a row: Answer… opens the panel. */
  | { kind: 'panel' }
  /** `label` opens the ticket. */
  | { kind: 'ticket'; label: 'Answer…' | 'Review…' | 'Request changes…'; approve: boolean };

export function offerFor(q: OpenQuestion): Offer {
  switch (q.kind) {
    case 'permission':
      return { kind: 'buttons', other: false, buttons: q.options.map((o) => ({ label: o.label, reply: { type: 'option', optionId: o.id } })) };
    case 'ticket':
      // Approving a plan change rewrites the plan: never from one line.
      if (q.planChange) return { kind: 'ticket', label: 'Review…', approve: false };
      return q.approval ? { kind: 'ticket', label: 'Request changes…', approve: true } : { kind: 'ticket', label: 'Answer…', approve: false };
    case 'question': {
      const groups = new QuestionForm(signal(q.fields)).groups();
      const [field, ...rest] = groups[0] ?? [];
      if (groups.length !== 1 || field.kind !== 'single' || !field.options.length) return { kind: 'panel' };
      return {
        kind: 'buttons',
        other: rest.length > 0,
        buttons: field.options.map((o) => ({ label: o.title, reply: { type: 'fields', content: { [field.key]: o.value } } })),
      };
    }
  }
}

export interface Asked {
  connection: string;
  q: OpenQuestion;
}

/**
 * Ticket questions by workspace, the others by the row they belong to: a plain
 * subagent has none, so its lead's. Each list keeps the order of `open`. What
 * has no place (an older remote names no agent) is left out.
 */
export function placeQuestions(open: Asked[], boxes: WallBox[]): { tickets: Map<string, Asked[]>; byAgent: Map<string, Asked[]> } {
  const tickets = new Map<string, Asked[]>();
  const byAgent = new Map<string, Asked[]>();
  const put = (to: Map<string, Asked[]>, id: string, a: Asked) => to.set(id, [...(to.get(id) ?? []), a]);
  const rows = new Set(boxes.flatMap((b) => b.rows.map((r) => r.agent.id)));
  const parents = new Map(boxes.flatMap((b) => b.ws.agents.map((a) => [a.id, a.parentId] as const)));
  const spaces = new Set(boxes.map((b) => b.ws.id));
  for (const a of open) {
    if (a.q.kind === 'ticket') {
      if (spaces.has(a.q.workspaceId)) put(tickets, a.q.workspaceId, a);
      continue;
    }
    const asks = a.q.agentId;
    const row = [asks, asks && parents.get(asks)].find((id) => id && rows.has(id));
    if (row) put(byAgent, row, a);
  }
  return { tickets, byAgent };
}

/**
 * A ticket's question has its own row, so the agent that asked it is at work
 * like any other, unless it also has a card open.
 */
export function atWorkOnTickets(workspaces: WorkspaceDto[], open: Asked[]): WorkspaceDto[] {
  const tickets = new Set(open.filter((a) => a.q.kind === 'ticket').map((a) => a.q.agentId));
  for (const a of open) if (a.q.kind !== 'ticket') tickets.delete(a.q.agentId);
  const waits = (a: WorkspaceDto['agents'][number]) => a.status === 'needs_you' && tickets.has(a.id);
  return workspaces.map((w) => (w.agents.some(waits) ? { ...w, agents: w.agents.map((a) => (waits(a) ? { ...a, status: 'running' } : a)) } : w));
}

/** The boxes with their questions: a row that has one needs you. */
export function withQuestions(boxes: WallBox[], open: Asked[], now: number): WallBox[] {
  const { tickets, byAgent } = placeQuestions(open, boxes);
  return boxes.map((b) => ({
    ...b,
    tickets: tickets.get(b.ws.id) ?? [],
    rows: b.rows.map((r) => {
      const asks = byAgent.get(r.agent.id);
      return asks ? { ...r, asks, state: 'needs_you' as const, time: ago(asks[0].q.askedMs, now) } : r;
    }),
  }));
}
