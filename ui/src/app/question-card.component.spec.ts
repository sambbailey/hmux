import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { QuestionCardComponent, QuestionCard } from './question-card.component';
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
  template: `<hmx-question-card [card]="card()" [mock]="mock()" (answer)="answers.push($event)" (skip)="skips = skips + 1" (openMock)="opened = opened + 1" />`,
})
class Host {
  card = signal<QuestionCard>(CARD);
  mock = signal(false);
  opened = 0;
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

const ONE: QuestionCard = { ...CARD, fields: CARD.fields.slice(0, 2) };

describe('QuestionCardComponent', () => {
  it('shows Open mock only when there is one', async () => {
    const { f, el, button } = await setup(ONE);
    expect(button('Open mock')).toBeNull();
    expect(el.querySelector('.q-status')?.textContent).toContain('Waiting for input');
    f.componentInstance.mock.set(true);
    f.detectChanges();
    expect(button('Open mock')).not.toBeNull();
    expect(button('Open mock')!.classList).toContain('hmx-tb');
    expect(el.querySelector('.q-status')).toBeNull();
    expect(el.textContent).not.toContain('Waiting for input');
  });

  it('Open mock keeps the question and its picks', async () => {
    const { f, inputs, click, host } = await setup(ONE);
    host.mock.set(true);
    f.detectChanges();
    inputs('question_0')[0].click();
    f.detectChanges();
    click('Open mock');
    expect(host.opened).toBe(1);
    expect(host.answers).toEqual([]);
    expect(host.skips).toBe(0);
    expect(inputs('question_0')[0].checked).toBe(true);
  });

  it('Open mock stays while the card is folded', async () => {
    const { f, el, button, host } = await setup(ONE);
    host.mock.set(true);
    f.detectChanges();
    el.querySelector<HTMLButtonElement>('.q-toggle')!.click();
    f.detectChanges();
    expect(el.querySelector('.q-body')).toBeNull();
    button('Open mock')!.click();
    expect(host.opened).toBe(1);
  });

  it('with several questions Open mock follows the tabs', async () => {
    const { f, el, host } = await setup();
    host.mock.set(true);
    f.detectChanges();
    const head = Array.from(el.querySelector('.q-head')!.children).map((c) => c.getAttribute('class') ?? '');
    expect(head.indexOf('q-tabs')).toBeLessThan(head.findIndex((c) => c.includes('q-mock')));
  });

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

describe('QuestionCardComponent keys', () => {
  it('the next question starts at its top', async () => {
    const { el, f } = await setup();
    el.querySelector('.q-body')!.scrollTop = 90;
    ([...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === 'Next') as HTMLButtonElement).click();
    f.detectChanges();
    await f.whenStable();
    expect(el.querySelector('.q-body')!.scrollTop).toBe(0);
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
