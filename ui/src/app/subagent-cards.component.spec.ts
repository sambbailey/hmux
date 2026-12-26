import { ComponentFixture, TestBed } from '@angular/core/testing';
import { AcpTabState, HmuxApi } from './api.service';
import { QuestionCardComponent } from './question-card.component';
import { SubagentCardsComponent } from './subagent-cards.component';
import type { SubName } from './subagent-names.service';
import { By } from '@angular/platform-browser';

const ask = (id: string, name: string, tab: AcpTabState): SubName => ({ id, name, state: 'needs_you', tab });
const perm = (request_id: string, title = 'Run npm test'): AcpTabState => ({
  type: 'permission',
  request_id,
  title,
  options: [
    { id: 'allow-once', label: 'Allow', kind: 'allow_once' },
    { id: 'reject', label: 'Deny', kind: 'reject_once' },
  ],
});
const question: AcpTabState = { type: 'question', request_id: 'q1', message: 'Which one?', fields: [] };

describe('SubagentCardsComponent', () => {
  let f: ComponentFixture<SubagentCardsComponent>;
  let el: HTMLElement;
  const api = { acpPermission: vi.fn().mockResolvedValue(undefined), acpAnswerQuestion: vi.fn().mockResolvedValue(undefined) };
  const show = (names: SubName[]) => {
    f.componentRef.setInput('names', names);
    f.detectChanges();
  };
  beforeEach(() => {
    vi.clearAllMocks();
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    f = TestBed.createComponent(SubagentCardsComponent);
    el = f.nativeElement;
  });

  it('shows a permission card headed with the subagent name', () => {
    show([ask('s1', 'tests', perm('r1'))]);
    expect(el.querySelector('.p-text')!.textContent!.trim()).toBe('tests wants to Run npm test');
    expect(el.querySelector('.permission')!.getAttribute('aria-label')).toBe('Permission request from tests');
  });

  it('answers the subagent, not the lead', () => {
    show([ask('s1', 'tests', perm('r1'))]);
    const [allow, deny] = [...el.querySelectorAll<HTMLButtonElement>('.p-actions button')];
    expect(deny.classList.contains('reject')).toBe(true);
    allow.click();
    expect(api.acpPermission).toHaveBeenCalledWith('s1', 'r1', 'allow-once');
  });

  it('answers and skips a question', () => {
    show([ask('s1', 'tests', question)]);
    expect(el.querySelector('.q-head-title')!.textContent).toBe('tests has a question');
    const card = f.debugElement.query(By.directive(QuestionCardComponent)).componentInstance as QuestionCardComponent;
    card.answer.emit({ a: 'x' });
    expect(api.acpAnswerQuestion).toHaveBeenLastCalledWith('s1', 'q1', 'accept', { a: 'x' });
    card.skip.emit();
    expect(api.acpAnswerQuestion).toHaveBeenLastCalledWith('s1', 'q1', 'decline');
  });

  it('two at once are two cards in list order, and a refresh keeps them', () => {
    show([ask('s1', 'tests', perm('r1')), ask('s2', 'docs', perm('r2', 'Edit a.md'))]);
    const cards = [...el.querySelectorAll('.permission')];
    expect(cards.map((c) => c.querySelector('.p-text')!.textContent!.trim())).toEqual(['tests wants to Run npm test', 'docs wants to Edit a.md']);
    show([ask('s1', 'tests', perm('r1')), ask('s2', 'docs', perm('r2', 'Edit a.md'))]);
    expect(el.querySelectorAll('.permission')[1]).toBe(cards[1]);
  });

  it('draws nothing when none asks', () => {
    show([{ id: 's1', name: 'tests', state: 'working', tab: { type: 'running' } }]);
    expect(el.querySelector('.cards')).toBeNull();
  });

  it('an answer being typed survives a refresh of the list', () => {
    const q = (): AcpTabState => ({ type: 'question', request_id: 'q1', message: 'Which?', fields: [{ key: 'k', title: 'Name', kind: 'text' }] } as AcpTabState);
    show([ask('s1', 'tests', q())]);
    const box = () => el.querySelector<HTMLInputElement>('hmx-question-card input')!;
    box().value = 'half';
    box().dispatchEvent(new Event('input'));
    show([ask('s1', 'tests', q())]);
    expect(box().value).toBe('half');
    el.querySelector<HTMLButtonElement>('hmx-question-card button[type=submit]')!.click();
    expect(api.acpAnswerQuestion).toHaveBeenLastCalledWith('s1', 'q1', 'accept', { k: 'half' });
  });
});
