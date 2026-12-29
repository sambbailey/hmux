import { signal } from '@angular/core';
import { OpenQuestion, Reply } from '../open-question';
import { QuestionForm } from '../question-form';

/** What can be done about a question on its card. */
export type Offer =
  /** `other`: a typed answer is possible too, beside the sidebar. */
  | { kind: 'buttons'; buttons: { label: string; reply: Reply }[]; other: boolean }
  /** Too long for a card: Answer… opens the agent. */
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
