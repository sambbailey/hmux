import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, HmuxApi } from './api.service';
import { ModelPickerComponent, matchesModel } from './model-picker.component';
import { HELD_HINT, slashCommandWrites, MODELS, ModelSwitcher, modelByValue } from './model';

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
  const api = {
    writePane: vi.fn(async (_id: string, _d: string) => {}),
    setModelChoice: vi.fn(async (_id: string, _c: string | null) => {}),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set(agent);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const btn = () => el.querySelector<HTMLButtonElement>('.model-btn')!;
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const search = () => el.querySelector<HTMLInputElement>('.panel input')!;
  const row = (key: string) => el.querySelector<HTMLButtonElement>(`.row[data-key="${key}"]`)!;
  const rows = () => Array.from(el.querySelectorAll<HTMLButtonElement>('.row'));
  const sectionTitles = () => Array.from(el.querySelectorAll('.sec-title')).map((s) => s.textContent!.trim());
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const openPanel = async () => {
    btn().click();
    await settle();
  };
  const type = async (q: string) => {
    search().value = q;
    search().dispatchEvent(new Event('input'));
    await settle();
  };
  const key = async (k: string) => {
    search().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, api, btn, panel, search, row, rows, sectionTitles, settle, openPanel, type, key };
}

describe('matchesModel', () => {
  it('matches every word against name, note and value', () => {
    const sonnet = modelByValue('claude-sonnet-5-5')!;
    expect(matchesModel(sonnet, '')).toBe(true);
    expect(matchesModel(sonnet, 'son 5.5')).toBe(true);
    expect(matchesModel(sonnet, 'SONNET')).toBe(true);
    expect(matchesModel(sonnet, 'opus')).toBe(false);
    expect(matchesModel(MODELS()[0], 'recommended')).toBe(true);
  });
});

describe('ModelPickerComponent', () => {
  it('a pill with the model name and an up chevron; on Default a muted "Default ·" prefix', async () => {
    const t = await setup({ ...opus, modelChoice: 'claude-opus-5-5' });
    expect(t.btn().textContent!.trim()).toBe('Opus 5.5');
    expect(t.btn().querySelector('.def')).toBeNull();
    expect(t.btn().classList).toContain('hmx-pill');
    expect(t.btn().querySelector('svg.chev')).toBeTruthy();
    t.f.componentInstance.agent.set(opus);
    await t.settle();
    expect(t.btn().querySelector('.def')!.textContent!.trim()).toBe('Default ·');
    expect(t.btn().querySelector('.name')!.textContent).toBe('Opus 5.5');
    expect(t.btn().getAttribute('aria-label')).toBe('Model: Default, Opus 5.5. Change model');
    // Default, nothing reported yet: just "Default".
    t.f.componentInstance.agent.set({ id: 'a2', name: 'x', status: 'idle' });
    await t.settle();
    expect(t.btn().textContent!.trim()).toBe('Default');
    // An explicit choice not reported yet: its name.
    t.f.componentInstance.agent.set({ id: 'a3', name: 'x', status: 'idle', modelChoice: 'claude-haiku-4-5' });
    await t.settle();
    expect(t.btn().textContent!.trim()).toBe('Haiku 4.5');
    // An unlisted choice, nothing reported: "Model".
    t.f.componentInstance.agent.set({ id: 'a4', name: 'x', status: 'idle', modelChoice: 'opus' });
    await t.settle();
    expect(t.btn().textContent!.trim()).toBe('Model');
  });

  it('opens an upward panel above the pill with a focused search, Favorites and All models', async () => {
    const t = await setup();
    expect(t.panel()).toBeNull();
    t.btn().getBoundingClientRect = () => ({ top: 700, bottom: 730, left: 1100, right: 1200 }) as DOMRect;
    await t.openPanel();
    const p = t.panel()!;
    expect(p.classList).toContain('hmx-pop');
    expect(p.classList).toContain('up');
    // Anchored by its bottom edge just above the pill, right-aligned with it.
    expect(p.style.bottom).toBe(`${window.innerHeight - 700 + 6}px`);
    expect(p.style.right).toBe(`${window.innerWidth - 1200}px`);
    expect(p.style.top).toBe('');
    expect(t.search().placeholder).toBe('Select a model…');
    expect(document.activeElement).toBe(t.search());
    expect(t.sectionTitles()).toEqual(['Favorites', 'All models']);
    expect(t.rows().map((r) => r.dataset['key'])).toEqual([
      'fav-default',
      ...MODELS().map((m) => `all-${m.value}`),
    ]);
    expect(t.row('fav-default').querySelector('.label')!.textContent).toBe('Default');
    expect(t.row('fav-default').querySelector('.note')!.textContent).toBe('(recommended)');
    expect(t.btn().getAttribute('aria-expanded')).toBe('true');
  });

  it('no choice (Claude Code default) ticks Default, not the model it resolved to, and shows that model after it', async () => {
    const t = await setup();
    await t.openPanel();
    const checked = t.rows().filter((r) => r.querySelector('.check')!.textContent === '✓');
    expect(checked.map((r) => r.dataset['key'])).toEqual(['fav-default', 'all-default']);
    expect(t.row('all-claude-opus-5-5').getAttribute('aria-selected')).toBe('false');
    // Spaced by the row's flex gap: "Default (recommended) · Opus 5.5 ✓".
    expect(Array.from(t.row('fav-default').children).map((c) => c.textContent)).toEqual([
      'Default',
      '(recommended)',
      '· Opus 5.5',
      '✓',
    ]);
    expect(t.row('fav-default').querySelector('.resolved')!.textContent).toBe('· Opus 5.5');
    expect(t.row('all-claude-opus-5-5').querySelector('.resolved')).toBeNull();
  });

  it('Default with no model reported yet has no secondary text; an explicit choice none', async () => {
    const t = await setup({ id: 'a2', name: 'x', status: 'idle' });
    await t.openPanel();
    expect(t.row('fav-default').querySelector('.check')!.textContent).toBe('✓');
    expect(t.row('fav-default').querySelector('.resolved')).toBeNull();
    t.btn().click();
    t.f.componentInstance.agent.set({ ...opus, modelChoice: 'claude-opus-5-5' });
    await t.settle();
    await t.openPanel();
    expect(t.row('fav-default').querySelector('.resolved')).toBeNull();
  });

  it('an alias choice ticks the listed model it reports', async () => {
    const t = await setup({ ...opus, modelChoice: 'opus' });
    await t.openPanel();
    const checked = t.rows().filter((r) => r.querySelector('.check')!.textContent === '✓');
    expect(checked.map((r) => r.dataset['key'])).toEqual(['all-claude-opus-5-5']);
  });

  it('the highlight starts on the chosen row', async () => {
    const active = (t: Awaited<ReturnType<typeof setup>>) => t.el.querySelector<HTMLElement>('.row.active')?.dataset['key'];
    const t = await setup({ ...opus, modelChoice: 'claude-haiku-4-5', model: 'Haiku 4.5', modelId: 'claude-haiku-4-5' });
    await t.openPanel();
    expect(active(t)).toBe('all-claude-haiku-4-5');
    await t.key('ArrowDown');
    expect(active(t)).toBe('all-claude-sonnet-5');
    t.btn().click();
    t.f.componentInstance.agent.set(opus);
    await t.settle();
    await t.openPanel();
    expect(active(t)).toBe('fav-default');
  });

  it('the chosen model has a ✓ on the right (by value), and only that one', async () => {
    const t = await setup({ ...opus, modelId: 'claude-opus-5-5[1m]', modelChoice: 'claude-opus-5-5' });
    await t.openPanel();
    const checked = t.rows().filter((r) => r.querySelector('.check')!.textContent === '✓');
    expect(checked.map((r) => r.dataset['key'])).toEqual(['all-claude-opus-5-5']);
    expect(t.row('all-claude-opus-5-5').getAttribute('aria-selected')).toBe('true');
    // The check sits after the name (right-aligned via margin-left: auto).
    expect(t.row('all-claude-opus-5-5').lastElementChild!.classList).toContain('check');
  });

  it('typing filters; sections with no match disappear; nothing matching says so', async () => {
    const t = await setup();
    await t.openPanel();
    await t.type('fable');
    expect(t.sectionTitles()).toEqual(['All models']);
    expect(t.rows().map((r) => r.dataset['value'])).toEqual(['claude-fable-5-2', 'claude-fable-5-1', 'claude-fable-5']);
    await t.type('default');
    expect(t.sectionTitles()).toEqual(['Favorites', 'All models']);
    await t.type('gpt');
    expect(t.rows()).toEqual([]);
    expect(t.panel()!.querySelector('.none')!.textContent).toContain('No models match');
  });

  it('↑/↓ move the highlight (wrapping), Enter picks it', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      await t.openPanel();
      const active = () => t.el.querySelector<HTMLElement>('.row.active')?.dataset['key'];
      expect(active()).toBe('fav-default');
      await t.key('ArrowDown');
      expect(active()).toBe('all-default');
      await t.key('ArrowUp');
      await t.key('ArrowUp');
      expect(active()).toBe(`all-${MODELS().at(-1)!.value}`);
      // Filtering resets the highlight to the first match.
      await t.type('sonnet');
      expect(active()).toBe('all-claude-sonnet-5-5');
      await t.key('ArrowDown');
      expect(active()).toBe('all-claude-sonnet-5');
      await t.key('Enter');
      await vi.advanceTimersByTimeAsync(600);
      t.f.detectChanges();
      expect(t.api.writePane.mock.calls).toEqual(slashCommandWrites('/model claude-sonnet-5').map((d) => ['a1', d]));
      expect(t.panel()).toBeNull();
      expect(t.f.componentInstance.picked).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('Esc and outside clicks close it; Esc returns focus to the pill', async () => {
    const t = await setup();
    await t.openPanel();
    await t.key('Escape');
    expect(t.panel()).toBeNull();
    expect(document.activeElement).toBe(t.btn());
    await t.openPanel();
    t.el.querySelector<HTMLElement>('.outside')!.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await t.settle();
    expect(t.panel()).toBeNull();
    // Reopening starts with a clear search.
    await t.openPanel();
    await t.type('opus');
    t.btn().click();
    await t.openPanel();
    expect(t.search().value).toBe('');
  });

  it('clicking a row types /model <value> then Enter and shows the pick dimmed until confirmed', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      await t.openPanel();
      t.row('all-claude-fable-5-2').click();
      await vi.advanceTimersByTimeAsync(600);
      t.f.detectChanges();
      expect(t.api.writePane.mock.calls).toEqual(slashCommandWrites('/model claude-fable-5-2').map((d) => ['a1', d]));
      expect(t.btn().textContent!.trim()).toBe('Fable 5.2');
      expect(t.btn().classList).toContain('pending');
      await t.openPanel();
      expect(t.row('all-claude-fable-5-2').querySelector('.check')!.textContent).toBe('✓');
      t.btn().click();
      // The statusline reports the new model: the real name, not dimmed.
      t.f.componentInstance.agent.set({ ...opus, model: 'Fable 5.2', modelId: 'claude-fable-5-2' });
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Fable 5.2');
      expect(t.btn().classList).not.toContain('pending');
    } finally {
      vi.useRealTimers();
    }
  });

  it('an unconfirmed pick falls back to the reported model after a while', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      await t.openPanel();
      t.row('all-claude-haiku-4-5').click();
      await vi.advanceTimersByTimeAsync(600);
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Haiku 4.5');
      await vi.advanceTimersByTimeAsync(31_000);
      t.f.detectChanges();
      expect(t.btn().textContent!.trim()).toBe('Opus 5.5');
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(['running', 'needs_you'])('while %s a pick is held under a note and nothing is sent until idle', async (status) => {
    const t = await setup({ ...opus, status });
    await t.openPanel();
    expect(t.rows().length).toBe(MODELS().length + 1);
    expect(t.rows().every((r) => !r.disabled)).toBe(true);
    const note = t.panel()!.firstElementChild as HTMLElement;
    expect(note.classList).toContain('busy');
    expect(note.textContent).toContain(HELD_HINT);
    t.row('all-claude-haiku-5-5').click();
    await new Promise((r) => setTimeout(r, 600));
    t.f.detectChanges();
    expect(t.api.writePane).not.toHaveBeenCalled();
    expect(t.btn().classList).toContain('pending');
    expect(t.btn().textContent).toContain('Haiku 5.5');
    // The task ends: the held pick goes out.
    t.f.componentInstance.agent.set({ ...opus, status: 'idle' });
    t.f.detectChanges();
    await new Promise((r) => setTimeout(r, 600));
    expect(t.api.writePane.mock.calls.map((c) => c[1])).toContain('/model claude-haiku-5-5');
  });

  it('a stopped agent has its rows disabled and nothing is sent', async () => {
    const t = await setup({ ...opus, status: 'stopped' });
    await t.openPanel();
    expect(t.rows().every((r) => r.disabled)).toBe(true);
    t.row('all-claude-haiku-5-5').click();
    await t.key('Enter');
    expect(t.api.writePane).not.toHaveBeenCalled();
    expect(await TestBed.inject(ModelSwitcher).choose({ ...opus, status: 'stopped' }, MODELS()[4])).toBe(false);
  });

  it('picking records the choice: a model by value, Default as null; the ✓ follows at once', async () => {
    vi.useFakeTimers();
    try {
      const t = await setup({ ...opus, modelChoice: 'claude-opus-5-5' });
      await t.openPanel();
      t.row('fav-default').click();
      await vi.advanceTimersByTimeAsync(600);
      t.f.detectChanges();
      expect(t.api.writePane.mock.calls[2]).toEqual(['a1', '/model default']);
      expect(t.api.setModelChoice).toHaveBeenLastCalledWith('a1', null);
      // Optimistic: Default before the backend's event arrives, never dimmed.
      expect(t.btn().querySelector('.def')!.textContent).toBe('Default ·');
      expect(t.btn().querySelector('.name')!.textContent).toBe('Opus 5.5');
      expect(t.btn().classList).not.toContain('pending');
      await t.openPanel();
      expect(t.row('fav-default').querySelector('.check')!.textContent).toBe('✓');
      expect(t.row('all-claude-opus-5-5').querySelector('.check')!.textContent).toBe('');
      t.row('all-claude-sonnet-5').click();
      await vi.advanceTimersByTimeAsync(600);
      t.f.detectChanges();
      expect(t.api.setModelChoice).toHaveBeenLastCalledWith('a1', 'claude-sonnet-5');
      await t.openPanel();
      expect(t.row('fav-default').querySelector('.check')!.textContent).toBe('');
      expect(t.row('all-claude-sonnet-5').querySelector('.check')!.textContent).toBe('✓');
    } finally {
      vi.useRealTimers();
    }
  });

  it('done counts as idle', async () => {
    const t = await setup({ ...opus, status: 'done' });
    await t.openPanel();
    expect(t.row('all-claude-haiku-5-5').disabled).toBe(false);
    expect(t.panel()!.querySelector('.busy')).toBeNull();
  });
});
