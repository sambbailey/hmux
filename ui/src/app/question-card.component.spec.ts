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
  template: `<hmx-question-card [card]="card()" (answer)="answers.push($event)" (skip)="skips = skips + 1" />`,
})
class Host {
  card = signal<QuestionCard>(CARD);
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
  const submit = () => {
    el.querySelector<HTMLButtonElement>('button[type=submit]')!.click();
    f.detectChanges();
  };
  const key = (target: HTMLElement, k: string) => {
    target.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    f.detectChanges();
  };
  return { f, el, inputs, submit, key, host: f.componentInstance };
}

describe('QuestionCardComponent', () => {
  it('renders single as radios, multi as checkboxes, text as an input', async () => {
    const { inputs } = await setup();
    expect(inputs('question_0').map((i) => i.type)).toEqual(['radio', 'radio']);
    expect(inputs('question_1').map((i) => i.type)).toEqual(['checkbox', 'checkbox']);
    expect(inputs('question_0_custom').map((i) => i.type)).toEqual(['text']);
  });

  it('shows the message, field title and description, and option descriptions', async () => {
    const { el } = await setup();
    expect(el.querySelector('.q-msg')!.textContent).toContain('Please answer the following questions.');
    const first = el.querySelector('[data-key="question_0"]')!;
    expect(first.textContent).toContain('Colour');
    expect(first.textContent).toContain('Which colour?');
    expect(first.textContent).toContain('warm');
  });

  it('shows a picked option’s preview in a monospace pre', async () => {
    const { el, inputs, f } = await setup();
    expect(el.querySelector('.q-preview')).toBeNull();
    inputs('question_0')[1].click();
    f.detectChanges();
    const pre = el.querySelector<HTMLElement>('pre.q-preview')!;
    expect(pre.textContent).toBe('fn blue() {}');
  });

  it('submit emits only the filled fields', async () => {
    const { inputs, submit, host, f } = await setup();
    inputs('question_0')[0].click();
    inputs('question_1')[1].click();
    const other = inputs('question_0_custom')[0];
    other.value = '   ';
    other.dispatchEvent(new Event('input'));
    f.detectChanges();
    submit();
    expect(host.answers).toEqual([{ question_0: 'Red', question_1: ['B'] }]);
  });

  it('submit with nothing picked emits an empty answer', async () => {
    const { submit, host } = await setup();
    submit();
    expect(host.answers).toEqual([{}]);
  });

  it('skip emits skip', async () => {
    const { el, host } = await setup();
    Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === 'Skip')!.click();
    expect(host.skips).toBe(1);
    expect(host.answers).toEqual([]);
  });

  it('arrow keys move between options (picking a radio), click ticks, Enter submits', async () => {
    const { inputs, key, host, f } = await setup();
    const radios = inputs('question_0');
    radios[0].focus();
    key(radios[0], 'ArrowDown');
    expect(document.activeElement).toBe(inputs('question_0')[1]);
    const boxes = inputs('question_1');
    boxes[0].focus();
    key(boxes[0], 'ArrowDown');
    expect(document.activeElement).toBe(inputs('question_1')[1]);
    inputs('question_1')[1].click();
    f.detectChanges();
    key(inputs('question_1')[1], 'Enter');
    expect(host.answers).toEqual([{ question_0: 'Blue', question_1: ['B'] }]);
  });

  it('Enter in the text box submits once', async () => {
    const { inputs, key, host, f } = await setup();
    const other = inputs('question_0_custom')[0];
    other.value = 'teal';
    other.dispatchEvent(new Event('input'));
    f.detectChanges();
    key(other, 'Enter');
    expect(host.answers).toEqual([{ question_0_custom: 'teal' }]);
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

  it('a new card starts empty', async () => {
    const { inputs, f, submit, host } = await setup();
    inputs('question_0')[0].click();
    f.componentInstance.card.set({ ...CARD, request_id: '42' });
    f.detectChanges();
    submit();
    expect(host.answers).toEqual([{}]);
  });
});
