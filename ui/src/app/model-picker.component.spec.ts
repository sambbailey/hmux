import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, HmuxApi } from './api.service';
import { ModelPickerComponent } from './model-picker.component';
import { BUSY_HINT, ModelSwitcher } from './model';

const opus: AgentDto = { id: 'a1', name: 'agent 1', status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' };

@Component({
  imports: [ModelPickerComponent],
  template: `<hmx-model-picker [agent]="agent()" (picked)="picked = picked + 1" /><button class="outside">x</button>`,
})
class Host {
  agent = signal<AgentDto>(opus);
  picked = 0;
}

async function setup(agent: AgentDto = opus) {
  const api = { writePane: vi.fn(async (_id: string, _d: string) => {}) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set(agent);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const btn = () => el.querySelector<HTMLButtonElement>('.model-btn')!;
  const card = () => el.querySelector<HTMLElement>('.card');
  const item = (alias: string) => el.querySelector<HTMLButtonElement>(`.item[data-alias="${alias}"]`)!;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  return { f, el, api, btn, card, item, settle };
}

describe('ModelPickerComponent', () => {
  it('shows the model name with a chevron; unknown reads "Model"', async () => {
    const t = await setup();
    expect(t.btn().textContent!.trim()).toBe('Opus 5.5');
    expect(t.btn().querySelector('svg.chev')).toBeTruthy();
    t.f.componentInstance.agent.set({ id: 'a2', name: 'x', status: 'idle' });
    await t.settle();
    expect(t.btn().textContent!.trim()).toBe('Model');
  });

  it('click opens a popover with Opus / Sonnet / Haiku / Default; the current one is checked', async () => {
    const t = await setup();
    expect(t.card()).toBeNull();
    t.btn().click();
    await t.settle();
    const items = Array.from(t.card()!.querySelectorAll('.item')).map((b) => b.textContent!.trim());
    expect(items).toEqual(['✓Opus', 'Sonnet', 'Haiku', 'Default']);
    expect(t.item('opus').getAttribute('aria-checked')).toBe('true');
    expect(t.btn().getAttribute('aria-expanded')).toBe('true');
    // Esc and outside clicks close it.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await t.settle();
    expect(t.card()).toBeNull();
    t.btn().click();
    await t.settle();
    t.el.querySelector<HTMLElement>('.outside')!.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await t.settle();
    expect(t.card()).toBeNull();
  });

  it('picking types /model <alias> then Enter, closes, and shows the pick dimmed until confirmed', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      t.btn().click();
      await t.settle();
      t.item('sonnet').click();
      await vi.advanceTimersByTimeAsync(100);
      t.f.detectChanges();
      expect(t.api.writePane.mock.calls).toEqual([
        ['a1', '/model sonnet'],
        ['a1', '\r'],
      ]);
      expect(t.card()).toBeNull();
      expect(t.f.componentInstance.picked).toBe(1);
      expect(t.btn().textContent!.trim()).toBe('Sonnet');
      expect(t.btn().classList).toContain('pending');
      // The statusline reports the new model: the real name, not dimmed.
      t.f.componentInstance.agent.set({ ...opus, model: 'Sonnet 4.5', modelId: 'claude-sonnet-4-5' });
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Sonnet 4.5');
      expect(t.btn().classList).not.toContain('pending');
    } finally {
      vi.useRealTimers();
    }
  });

  it('an unconfirmed pick falls back to the reported model after a while', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      t.btn().click();
      await t.settle();
      t.item('haiku').click();
      await vi.advanceTimersByTimeAsync(100);
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Haiku');
      await vi.advanceTimersByTimeAsync(31_000);
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Opus 5.5');
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(['running', 'needs_you'])('while %s the items are disabled with a hint and nothing is sent', async (status) => {
    const t = await setup({ ...opus, status });
    t.btn().click();
    await t.settle();
    for (const a of ['opus', 'sonnet', 'haiku', 'default']) expect(t.item(a).disabled).toBe(true);
    expect(t.card()!.querySelector('.hint')!.textContent).toContain(BUSY_HINT);
    t.item('haiku').click();
    await t.settle();
    expect(t.api.writePane).not.toHaveBeenCalled();
    expect(await TestBed.inject(ModelSwitcher).choose({ ...opus, status }, { alias: 'haiku', label: 'Haiku' })).toBe(false);
    expect(t.api.writePane).not.toHaveBeenCalled();
  });

  it('done counts as idle', async () => {
    const t = await setup({ ...opus, status: 'done' });
    t.btn().click();
    await t.settle();
    expect(t.item('haiku').disabled).toBe(false);
    expect(t.card()!.querySelector('.hint')).toBeNull();
  });
});
