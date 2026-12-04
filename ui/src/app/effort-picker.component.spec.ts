import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, HmuxApi } from './api.service';
import { EffortPickerComponent } from './effort-picker.component';
import { ModelPickerComponent } from './model-picker.component';
import { PICKER_STYLES } from './picker-styles';
import { HELD_HINT, slashCommandWrites } from './model';

const medium: AgentDto = { id: 'a1', name: 'agent 1', status: 'idle', effort: 'medium' };

@Component({
  imports: [EffortPickerComponent],
  template: `<hmx-effort-picker [agent]="agent()" (picked)="picked = picked + 1" /><button class="outside">x</button>`,
})
class Host {
  agent = signal<AgentDto>(medium);
  picked = 0;
}

async function setup(agent: AgentDto = medium) {
  const api = { writePane: vi.fn(async (_id: string, _d: string) => {}) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set(agent);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const btn = () => el.querySelector<HTMLButtonElement>('.effort-btn')!;
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const rows = () => Array.from(el.querySelectorAll<HTMLButtonElement>('.row'));
  const row = (value: string) => el.querySelector<HTMLButtonElement>(`.row[data-value="${value}"]`)!;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const openPanel = async () => {
    btn().click();
    await settle();
  };
  const key = async (k: string) => {
    el.querySelector<HTMLElement>('.list')!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, api, btn, panel, rows, row, settle, openPanel, key };
}

describe('EffortPickerComponent', () => {
  it('pill_label_and_aria', async () => {
    const { btn } = await setup({ ...medium, effort: 'xhigh' });
    expect(btn().textContent).toContain('Extra high');
    expect(btn().getAttribute('aria-label')).toBe('Effort: Extra high. Change effort');
    expect(btn().getAttribute('aria-haspopup')).toBe('listbox');
    expect(btn().getAttribute('aria-expanded')).toBe('false');
    expect(btn().classList).toContain('hmx-pill');
  });

  it('opens_upward_panel_with_five_rows_no_search', async () => {
    const { el, panel, rows, openPanel, btn } = await setup();
    expect(panel()).toBeNull();
    await openPanel();
    expect(btn().getAttribute('aria-expanded')).toBe('true');
    expect(panel()!.classList).toContain('hmx-pop');
    expect(panel()!.classList).toContain('up');
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Low', 'Medium', 'High', 'Extra high', 'Max']);
    expect(el.querySelector('input')).toBeNull();
    expect(el.querySelector('.sec-title')).toBeNull();
    expect(el.querySelector('[role=listbox]')).not.toBeNull();
    expect(rows().every((r) => r.getAttribute('role') === 'option')).toBe(true);
  });

  it('renders_current_level_with_check', async () => {
    const { rows, row, openPanel } = await setup({ ...medium, effort: 'high' });
    await openPanel();
    expect(rows().filter((r) => r.querySelector('.check')!.textContent!.trim() === '✓').map((r) => r.dataset['value'])).toEqual(['high']);
    expect(row('high').getAttribute('aria-selected')).toBe('true');
    expect(row('low').getAttribute('aria-selected')).toBe('false');
    expect(row('high').classList).toContain('active');
  });

  it('click_types_effort_command_and_emits_picked', async () => {
    const { api, row, openPanel, f, panel, settle } = await setup();
    await openPanel();
    row('max').click();
    await settle();
    await new Promise((r) => setTimeout(r, 600));
    expect(api.writePane.mock.calls).toEqual(slashCommandWrites('/effort max').map((d) => ['a1', d]));
    expect(f.componentInstance.picked).toBe(1);
    expect(panel()).toBeNull();
  });

  it('arrow_keys_enter_pick_a_level', async () => {
    const { api, row, openPanel, key, f } = await setup({ ...medium, effort: 'low' });
    await openPanel();
    await key('ArrowDown');
    expect(row('medium').classList).toContain('active');
    await key('ArrowUp');
    await key('ArrowUp');
    expect(row('max').classList, 'wraps upward').toContain('active');
    await key('ArrowDown');
    expect(row('low').classList, 'wraps downward').toContain('active');
    await key('ArrowDown');
    await key('ArrowDown');
    await key('Enter');
    await new Promise((r) => setTimeout(r, 600));
    expect(api.writePane.mock.calls.map((c) => c[1])).toEqual(slashCommandWrites('/effort high'));
    expect(f.componentInstance.picked).toBe(1);
  });

  it('escape_and_outside_click_close', async () => {
    const { el, panel, openPanel, settle, btn } = await setup();
    await openPanel();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(panel()).toBeNull();
    expect(document.activeElement).toBe(btn());
    await openPanel();
    el.querySelector<HTMLElement>('.outside')!.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await settle();
    expect(panel()).toBeNull();
  });

  it('busy_agent_pick_is_held_under_a_note_and_sent_when_idle', async () => {
    const { f, el, api, btn, rows, row, openPanel, settle } = await setup({ ...medium, status: 'running' });
    await openPanel();
    expect(rows().every((r) => !r.disabled)).toBe(true);
    expect(el.querySelector('.busy')!.textContent).toContain(HELD_HINT);
    row('max').click();
    await settle();
    expect(api.writePane).not.toHaveBeenCalled();
    expect(btn().classList).toContain('pending');
    expect(btn().textContent).toContain('Max');
    f.componentInstance.agent.set({ ...medium, status: 'idle' });
    await settle();
    await new Promise((r) => setTimeout(r, 600));
    expect(api.writePane.mock.calls.map((c) => c[1])).toEqual(slashCommandWrites('/effort max'));
  });

  it('stopped_agent_rows_disabled', async () => {
    const { api, rows, row, openPanel, settle } = await setup({ ...medium, status: 'stopped' });
    await openPanel();
    expect(rows().every((r) => r.disabled)).toBe(true);
    row('max').click();
    await settle();
    expect(api.writePane).not.toHaveBeenCalled();
  });

  it('pending_pill_is_dimmed_then_follows_the_report', async () => {
    const { f, btn, row, openPanel, settle } = await setup();
    await openPanel();
    row('max').click();
    await settle();
    await new Promise((r) => setTimeout(r, 600));
    await settle();
    expect(btn().classList).toContain('pending');
    expect(btn().textContent).toContain('Max');
    // The statusline now reports the new level.
    f.componentInstance.agent.set({ ...medium, effort: 'max' });
    await settle();
    expect(btn().classList).not.toContain('pending');
    expect(btn().textContent).toContain('Max');
  });

  it('uses_the_same_style_block_as_the_model_picker', () => {
    const css = (c: unknown) => ((c as { ɵcmp: { styles: string[] } }).ɵcmp.styles ?? []).join('\n').replaceAll('%NS%', '');
    expect(PICKER_STYLES).toContain('var(--row-active)');
    for (const c of [ModelPickerComponent, EffortPickerComponent]) {
      const s = css(c);
      for (const rule of ['var(--row-active)', 'height: 30px', 'position: fixed', 'margin-left: auto']) {
        expect(s, `${c.name} has ${rule}`).toContain(rule);
      }
    }
    // One definition: the model picker no longer carries its own copy of the row rule.
    const own = (ModelPickerComponent as unknown as { ɵcmp: { styles: string[] } }).ɵcmp.styles.join('\n').replaceAll('%NS%', '');
    expect(own.split('var(--row-active)').length - 1).toBe(1);
  });

  it('check_stays_on_the_reported_level_while_a_pick_is_pending', async () => {
    const { row, rows, openPanel, settle, btn } = await setup();
    await openPanel();
    row('max').click();
    await settle();
    await new Promise((r) => setTimeout(r, 600));
    await settle();
    expect(btn().textContent).toContain('Max'); // the pill shows the pick, dimmed
    await openPanel();
    expect(rows().filter((r) => r.querySelector('.check')!.textContent!.trim() === '✓').map((r) => r.dataset['value'])).toEqual(['medium']);
    expect(row('medium').getAttribute('aria-selected')).toBe('true');
    expect(row('max').getAttribute('aria-selected')).toBe('false');
  });

  it('a_confirmed_pick_does_not_come_back_when_the_level_changes_again', async () => {
    const { f, btn, row, openPanel, settle } = await setup();
    await openPanel();
    row('max').click();
    await settle();
    await new Promise((r) => setTimeout(r, 600));
    f.componentInstance.agent.set({ ...medium, effort: 'max' }); // confirmed
    await settle();
    f.componentInstance.agent.set({ ...medium, effort: 'medium' }); // user typed /effort medium
    await settle();
    expect(btn().classList).not.toContain('pending');
    expect(btn().textContent).toContain('Medium');
  });

  it('stopped_pick_is_ignored_even_when_called_directly', async () => {
    const { f, api, key, openPanel, settle } = await setup({ ...medium, status: 'stopped' });
    await openPanel();
    await key('Enter');
    await settle();
    expect(api.writePane).not.toHaveBeenCalled();
    expect(f.componentInstance.picked).toBe(0);
  });
});
