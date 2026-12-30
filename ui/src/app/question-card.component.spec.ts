import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { QuestionCardComponent, QuestionCard, typedAnswerKey } from './question-card.component';
import { QuestionContent } from './api.service';

const CARD: QuestionCard = {
  type: 'question',
  request_id: '41',
  message: 'Please answer the following questions.',
  fields: [
    { key: 'question_0', title: 'Colour', description: 'Which colour?', kind: 'single', options: [
      { value: 'Red', title: 'Red', description: 'warm' },
      { value: 'Blue', title: 'Blue', preview: 'fn blue() {}' },
    ] },
    { key: 'question_0_custom', title: 'Other', description: 'Type your own answer (optional).', kind: 'text' },
    { key: 'question_1', title: 'Layers', kind: 'multi', options: [
      { value: 'A', title: 'A' },
      { value: 'B', title: 'B' },
    ] },
  ],
};

@Component({
  imports: [QuestionCardComponent],
  template: `<hmx-question-card [card]="card()" [joined]="joined()" [list]="list()" (answer)="answers.push($event)" (skip)="skips = skips + 1" />`,
})
class Host {
  card = signal<QuestionCard>(CARD);
  joined = signal(false);
  list = signal(false);
  answers: QuestionContent[] = [];
  skips = 0;
}

async function setup(card: QuestionCard = CARD) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.card.set(card);
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  const inputs = (key: string) => Array.from(el.querySelectorAll<HTMLInputElement>(`[data-key="${key}"] input`));
  const button = (text: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === text) ?? null;
  const click = (text: string) => {
    button(text)!.click();
    f.detectChanges();
  };
  const submit = () => {
    el.querySelector<HTMLButtonElement>('button[type=submit]')!.click();
    f.detectChanges();
  };
  const key = (target: HTMLElement, k: string) => {
    target.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    f.detectChanges();
  };
  return { f, el, inputs, button, click, submit, key, host: f.componentInstance };
}

describe('QuestionCardComponent', () => {
  it('shows one question at a time with its Other box, and tabs for each question', async () => {
    const { el, inputs } = await setup();
    expect(inputs('question_0').map((i) => i.type)).toEqual(['radio', 'radio']);
    expect(inputs('question_0_custom').map((i) => i.type)).toEqual(['text']);
    expect(inputs('question_1')).toEqual([]);
    expect(Array.from(el.querySelectorAll('[role=tab]')).map((t) => t.textContent!.trim())).toEqual(['Colour', 'Layers']);
    expect(el.querySelector('.q-msg')!.textContent).toContain('Question 1 of 2');
  });

  it('Next shows the next question, Back returns, picks are kept', async () => {
    const { inputs, click, button } = await setup();
    expect(button('Back')).toBeNull();
    expect(button('Submit')).toBeNull();
    inputs('question_0')[1].click();
    click('Next');
    expect(inputs('question_1').map((i) => i.type)).toEqual(['checkbox', 'checkbox']);
    expect(inputs('question_0')).toEqual([]);
    expect(button('Next')).toBeNull();
    expect(button('Submit')).not.toBeNull();
    click('Back');
    expect(inputs('question_0')[1].checked).toBe(true);
  });

  it('a tab jumps to its question', async () => {
    const { el, inputs, f } = await setup();
    el.querySelectorAll<HTMLButtonElement>('[role=tab]')[1].click();
    f.detectChanges();
    expect(inputs('question_1').length).toBe(2);
    expect(el.querySelectorAll('[role=tab]')[1].getAttribute('aria-selected')).toBe('true');
  });

  it('shows the question title, text and option descriptions', async () => {
    const { el } = await setup();
    const first = el.querySelector('[data-key="question_0"]')!;
    expect(first.textContent).toContain('Colour');
    expect(first.textContent).toContain('Which colour?');
    expect(first.textContent).toContain('warm');
  });

  it('a single question shows its message, no tabs, and Submit at once', async () => {
    const card: QuestionCard = { ...CARD, message: 'Which colour?', fields: CARD.fields.slice(0, 2) };
    const { el, button } = await setup(card);
    expect(el.querySelector('.q-msg')!.textContent).toContain('Which colour?');
    expect(el.querySelector('[role=tab]')).toBeNull();
    expect(button('Submit')).not.toBeNull();
    expect(button('Next')).toBeNull();
  });

  it('shows a picked option’s preview in a monospace pre', async () => {
    const { el, inputs, f } = await setup();
    expect(el.querySelector('.q-preview')).toBeNull();
    inputs('question_0')[1].click();
    f.detectChanges();
    expect(el.querySelector<HTMLElement>('pre.q-preview')!.textContent).toBe('fn blue() {}');
  });

  it('submit emits only the filled fields from every question', async () => {
    const { inputs, submit, click, host, f } = await setup();
    inputs('question_0')[0].click();
    const other = inputs('question_0_custom')[0];
    other.value = '   ';
    other.dispatchEvent(new Event('input'));
    f.detectChanges();
    click('Next');
    inputs('question_1')[1].click();
    f.detectChanges();
    submit();
    expect(host.answers).toEqual([{ question_0: 'Red', question_1: ['B'] }]);
  });

  it('submit with nothing picked emits an empty answer', async () => {
    const { submit, click, host } = await setup();
    click('Next');
    submit();
    expect(host.answers).toEqual([{}]);
  });

  it('skip emits skip from any question', async () => {
    const { click, host } = await setup();
    click('Skip');
    expect(host.skips).toBe(1);
    expect(host.answers).toEqual([]);
  });

  it('arrow keys move between options (picking a radio), Enter goes to the next question, then submits', async () => {
    const { inputs, key, host, f } = await setup();
    const radios = inputs('question_0');
    radios[0].focus();
    key(radios[0], 'ArrowDown');
    expect(document.activeElement).toBe(inputs('question_0')[1]);
    key(inputs('question_0')[1], 'Enter');
    expect(host.answers).toEqual([]);
    const boxes = inputs('question_1');
    boxes[0].focus();
    key(boxes[0], 'ArrowDown');
    expect(document.activeElement).toBe(inputs('question_1')[1]);
    inputs('question_1')[1].click();
    f.detectChanges();
    key(inputs('question_1')[1], 'Enter');
    expect(host.answers).toEqual([{ question_0: 'Blue', question_1: ['B'] }]);
  });

  it('Enter in the Other box goes on once', async () => {
    const { inputs, key, f } = await setup();
    const other = inputs('question_0_custom')[0];
    other.value = 'teal';
    other.dispatchEvent(new Event('input'));
    f.detectChanges();
    key(other, 'Enter');
    expect(inputs('question_1').length).toBe(2);
  });

  it('markup in card text is shown literally', async () => {
    const card: QuestionCard = { ...CARD, fields: [{ key: 'question_0', title: '<b>T</b>', kind: 'single', options: [{ value: 'x', title: '<b>x</b>', preview: '${a} <i>p</i>' }] }] };
    const { el, inputs, f } = await setup(card);
    expect(el.querySelector('b')).toBeNull();
    expect(el.textContent).toContain('<b>x</b>');
    inputs('question_0')[0].click();
    f.detectChanges();
    expect(el.querySelector('pre.q-preview')!.textContent).toBe('${a} <i>p</i>');
    expect(el.querySelector('i')).toBeNull();
  });

  it('a new card starts empty at its first question', async () => {
    const { inputs, f, click, submit, host } = await setup();
    inputs('question_0')[0].click();
    click('Next');
    f.componentInstance.card.set({ ...CARD, request_id: '42' });
    f.detectChanges();
    expect(inputs('question_0').length).toBe(2);
    click('Next');
    submit();
    expect(host.answers).toEqual([{}]);
  });

  it('collapses to the header and expands again, keeping picks', async () => {
    const { el, inputs, f, click, submit, host } = await setup();
    inputs('question_0')[1].click();
    f.detectChanges();
    const toggle = () => {
      el.querySelector<HTMLButtonElement>('.q-toggle')!.click();
      f.detectChanges();
    };
    toggle();
    expect(el.querySelector('.q-body')).toBeNull();
    expect(el.querySelector('.q-actions')).toBeNull();
    expect(el.querySelector('.q-head-title')).not.toBeNull();
    expect(el.querySelector('.q-toggle')!.getAttribute('aria-expanded')).toBe('false');
    toggle();
    expect(el.querySelector('.q-body')).not.toBeNull();
    expect(inputs('question_0')[1].checked).toBe(true);
    click('Next');
    submit();
    expect(host.answers).toEqual([{ question_0: 'Blue' }]);
  });

  it('a new card starts expanded', async () => {
    const { el, f } = await setup();
    el.querySelector<HTMLButtonElement>('.q-toggle')!.click();
    f.detectChanges();
    f.componentInstance.card.set({ ...CARD, request_id: '43' });
    f.detectChanges();
    expect(el.querySelector('.q-body')).not.toBeNull();
  });
});

describe('QuestionCardComponent joined to the message box', () => {
  const ONE: QuestionCard = { ...CARD, fields: CARD.fields.slice(0, 2) };

  afterEach(() => document.body.replaceChildren());

  async function joined(card: QuestionCard) {
    const t = await setup(card);
    t.host.joined.set(true);
    document.body.appendChild(t.el);
    t.f.detectChanges();
    return t;
  }

  it('one choice is numbered rows, and picking one answers', async () => {
    const { el, host } = await joined(ONE);
    const rows = [...el.querySelectorAll<HTMLButtonElement>('.q-row')];
    expect(rows.map((r) => [...r.children].map((c) => c.textContent))).toEqual([['1', 'Red', 'warm'], ['2', 'Blue']]);
    expect(el.textContent).toContain('Which colour?');
    expect(el.querySelector('input')).toBeNull();
    rows[0].click();
    expect(host.answers).toEqual([{ question_0: 'Red' }]);
  });

  it('arrows move between rows without answering, and show a preview', async () => {
    const { el, host, key, f } = await joined(ONE);
    const rows = [...el.querySelectorAll<HTMLButtonElement>('.q-row')];
    rows[0].focus();
    key(rows[0], 'ArrowDown');
    expect(document.activeElement).toBe(rows[1]);
    f.detectChanges();
    expect(el.querySelector('.q-preview')!.textContent).toBe('fn blue() {}');
    expect(host.answers).toEqual([]);
  });

  it('can be skipped', async () => {
    const { click, host } = await joined(ONE);
    click('Skip');
    expect(host.skips).toBe(1);
  });

  it('several questions keep their steps, tick boxes and Other', async () => {
    const { el, inputs, click, submit, host } = await joined(CARD);
    expect(el.querySelector('.q-row')).toBeNull();
    expect(el.querySelectorAll('[role=tab]').length).toBe(2);
    inputs('question_0')[1].click();
    click('Next');
    inputs('question_1')[0].click();
    inputs('question_1')[1].click();
    submit();
    expect(host.answers).toEqual([{ question_0: 'Blue', question_1: ['A', 'B'] }]);
  });

  it('knows which answer can be typed in the box instead', () => {
    expect(typedAnswerKey(ONE)).toBe('question_0_custom');
    expect(typedAnswerKey({ ...ONE, fields: ONE.fields.slice(0, 1) })).toBeNull();
    expect(typedAnswerKey(CARD)).toBeNull();
  });

  it('the ↵ that confirms an input method\'s word does not answer', async () => {
    const { el, host } = await setup();
    const other = el.querySelector<HTMLInputElement>('input[type=text]')!;
    const e = new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true, cancelable: true } as KeyboardEventInit);
    other.dispatchEvent(e);
    expect(e.defaultPrevented).toBe(false);
    expect(host.answers ?? []).toEqual([]);
  });
});

describe('QuestionCardComponent as a list in a planning chat', () => {
  const ONE: QuestionCard = {
    type: 'question',
    request_id: '42',
    message: 'm',
    fields: [
      { key: 'question_0', title: 'Speed', description: 'Which first?', kind: 'single', options: [
        { value: 'Speed (Recommended)', title: 'Speed (Recommended)', description: 'Fast, but rough' },
        { value: 'Looks', title: 'Looks', description: 'Slower' },
        { value: 'Both', title: 'Both' },
      ] },
      { key: 'question_0_custom', title: 'Other', kind: 'text' },
    ],
  };

  afterEach(() => document.body.replaceChildren());

  async function list(card: QuestionCard) {
    const t = await setup(card);
    t.host.list.set(true);
    document.body.appendChild(t.el);
    t.f.detectChanges();
    return { ...t, rows: () => [...t.el.querySelectorAll<HTMLButtonElement>('.q-row')] };
  }
  const part = (r: HTMLElement, c: string) => r.querySelector(c)?.textContent ?? null;

  it('numbers the choices, puts the trade-off under the name and marks the pick', async () => {
    const { el, rows, host } = await list(ONE);
    expect(el.querySelector('.q-rows')!.classList).toContain('list');
    expect(el.textContent).toContain('Which first?');
    expect(rows().map((r) => [part(r, '.q-n'), part(r, '.q-name'), part(r, '.q-rd'), part(r, '.q-pick')])).toEqual([
      ['1', 'Speed', 'Fast, but rough', 'Claude’s pick'],
      ['2', 'Looks', 'Slower', null],
      ['3', 'Both', null, null],
    ]);
    rows()[0].click();
    expect(host.answers).toEqual([{ question_0: 'Speed (Recommended)' }]);
  });

  it('arrows move, a number picks its row, Skip skips', async () => {
    const { rows, key, host, click } = await list(ONE);
    rows()[0].focus();
    key(rows()[0], 'ArrowDown');
    expect(document.activeElement).toBe(rows()[1]);
    expect(host.answers).toEqual([]);
    key(rows()[1], '9');
    expect(host.answers).toEqual([]);
    key(rows()[1], '2');
    expect(host.answers).toEqual([{ question_0: 'Looks' }]);
    click('Skip');
    expect(host.skips).toBe(1);
  });

  it('a number with a modifier held is a shortcut, not a pick', async () => {
    const { rows, host } = await list(ONE);
    rows()[0].dispatchEvent(new KeyboardEvent('keydown', { key: '2', metaKey: true, bubbles: true }));
    expect(host.answers).toEqual([]);
  });

  it('several questions, or tick boxes, keep the card', async () => {
    const { el, f, host } = await list(CARD);
    expect(el.querySelector('.q-row')).toBeNull();
    expect(el.querySelectorAll('[role=tab]').length).toBe(2);
    host.card.set({ ...CARD, fields: CARD.fields.slice(2) });
    f.detectChanges();
    expect(el.querySelector('.q-row')).toBeNull();
    expect(el.querySelectorAll('input[type=checkbox]').length).toBe(2);
  });
});
