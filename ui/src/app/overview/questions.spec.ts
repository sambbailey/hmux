import { QuestionField } from '../api.service';
import { OpenQuestion } from '../open-question';
import { offerFor } from './questions';

const base = { askedMs: 1, workspaceId: 'w', workspaceName: 'hmux', from: 'x' };
const single: QuestionField = { key: 'q0', title: 'Which?', kind: 'single', options: [{ value: 'a', title: 'First' }, { value: 'b', title: 'Second' }] };
const other: QuestionField = { key: 'q0o', title: 'Other', kind: 'text' };
const ask = (...fields: QuestionField[]): OpenQuestion => ({ ...base, key: 'k', kind: 'question', message: 'Which?', fields });
const ticket = (over: Partial<Extract<OpenQuestion, { kind: 'ticket' }>> = {}): OpenQuestion => ({ ...base, key: 't', kind: 'ticket', question: 'ok?', detail: null, file: null, approval: false, planChange: false, ...over });

describe('offerFor', () => {
  it('a permission gives its options', () => {
    const q: OpenQuestion = { ...base, key: 'k', kind: 'permission', title: 'Bash ls', options: [{ id: 'y', label: 'Allow', kind: 'allow_once' }, { id: 'n', label: 'Reject', kind: 'reject_once' }] };
    expect(offerFor(q)).toEqual({ kind: 'buttons', other: false, buttons: [{ label: 'Allow', reply: { type: 'option', optionId: 'y' } }, { label: 'Reject', reply: { type: 'option', optionId: 'n' } }] });
  });

  it('one choice gives its choices, and says when another answer is possible', () => {
    const buttons = [{ label: 'First', reply: { type: 'fields', content: { q0: 'a' } } }, { label: 'Second', reply: { type: 'fields', content: { q0: 'b' } } }];
    expect(offerFor(ask(single))).toEqual({ kind: 'buttons', other: false, buttons });
    expect(offerFor(ask(single, other))).toEqual({ kind: 'buttons', other: true, buttons });
  });

  it('anything longer is answered in the panel', () => {
    for (const q of [ask(single, { ...single, key: 'q1' }), ask({ ...single, kind: 'multi' }), ask({ key: 'q', title: 'Why?', kind: 'text' }), ask()]) expect(offerFor(q)).toEqual({ kind: 'panel' });
  });

  it('a ticket is approved, reviewed or answered', () => {
    expect(offerFor(ticket())).toEqual({ kind: 'ticket', label: 'Answer…', approve: false });
    expect(offerFor(ticket({ approval: true }))).toEqual({ kind: 'ticket', label: 'Request changes…', approve: true });
    expect(offerFor(ticket({ approval: true, planChange: true }))).toEqual({ kind: 'ticket', label: 'Review…', approve: false });
  });
});
