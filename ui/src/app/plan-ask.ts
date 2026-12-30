import { OpenAskDto, PlanQuestionDto, QuestionContent, QuestionField } from './api.service';
import { QuestionCard } from './question-card.component';

/** What the planner reads when the owner skips its question. */
export const YOUR_PICK = 'Go with your own pick.';

/** A planner's open question as the card every Claude question is on. */
export function planCard(a: OpenAskDto): QuestionCard {
  const plan = a.plan ?? [];
  const one = plan.length === 1;
  return {
    type: 'question',
    request_id: `plan-${a.id}-${a.question}`,
    message: one ? plan[0].question : '',
    fields: plan.flatMap((q, i) => {
      const description = (one ? [q.detail] : [q.question, q.detail]).filter(Boolean).join(' ') || null;
      const text = { key: `own${i}`, kind: 'text' as const };
      if (!q.choices.length) return [{ ...text, description }];
      const options = q.choices.map((c, n) => ({ value: String(n), title: c.name, description: c.line || null }));
      return [{ key: `q${i}`, kind: 'single', description, options }, { ...text, title: 'Other' }] as QuestionField[];
    }),
  };
}

/** The card's answers as the message the planner gets; with several questions, each under its own. */
export function planAnswer(plan: readonly PlanQuestionDto[], content: QuestionContent): string {
  const answers = plan.map((q, i) => {
    const pick = q.choices[Number(content[`q${i}`] ?? NaN)]?.name.replace(/\s*\(recommended\)\s*$/i, '');
    const own = content[`own${i}`];
    return [pick, typeof own === 'string' ? own.trim() : ''].filter(Boolean).join('\n') || 'Not answered.';
  });
  return plan.length === 1 ? answers[0] : plan.map((q, i) => `${q.question}\n${answers[i]}`).join('\n\n');
}
