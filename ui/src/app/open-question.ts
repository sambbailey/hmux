import { AskOptionDto, PermissionOption, QuestionContent, QuestionField } from './api.service';

/** One question waiting on the owner (`open_questions`). `key` names it and no other. */
export type OpenQuestion = {
  key: string;
  askedMs: number;
  workspaceId: string;
  workspaceName: string;
  /** `T-87`, a tab's name, or `<subagent> · <lead>`. */
  from: string;
  /** The tab that asks: a subagent's own, or a ticket's last. Absent when that tab is gone, or from an older remote. */
  agentId?: string;
} & (
  | { kind: 'ticket'; question: string; detail: string | null; file: string | null; approval: boolean; planChange: boolean; ticketId?: number; ticketTitle?: string; options?: AskOptionDto[]; mustAsk?: string | null; planApproval?: boolean }
  | { kind: 'question'; message: string; fields: QuestionField[]; ticketId?: number; ticketTitle?: string; mustAsk?: string | null }
  | { kind: 'permission'; title: string; options: PermissionOption[] }
);

export type Reply =
  | { type: 'text' | 'changes'; text: string }
  | { type: 'approve' }
  | { type: 'skip' }
  | { type: 'fields'; content: QuestionContent }
  | { type: 'option'; optionId: string };

export function titleOf(q: OpenQuestion): string {
  switch (q.kind) {
    case 'ticket':
      return q.question;
    case 'question':
      return q.message;
    case 'permission':
      return q.title;
  }
}

/** A plan to approve is named by its ticket: the question is why it waits. */
export function headlineOf(q: OpenQuestion): string {
  return (q.kind === 'ticket' && q.planApproval && q.ticketTitle) || titleOf(q);
}
