import { PermissionOption, QuestionContent, QuestionField } from '../app/api.service';

/** One question waiting on the owner (`open_questions`). `key` names it and no other. */
export type OpenQuestion = {
  key: string;
  askedMs: number;
  workspaceId: string;
  workspaceName: string;
  /** `T-87`, a tab's name, or `<subagent> · <lead>`. */
  from: string;
} & (
  | { kind: 'ticket'; question: string; detail: string | null; file: string | null; approval: boolean; planChange: boolean }
  | { kind: 'question'; message: string; fields: QuestionField[] }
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
