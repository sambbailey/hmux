import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, ScheduleDto, TriggerDto, TriggerInput, TriggersDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { ScheduleDialogComponent } from './schedule-dialog.component';
import { SchedulesService } from './schedules.service';
import { scheduleApi, trigger, triggers } from './schedules.testing';

/** Sunday 27 December 2026, 12:00 UTC. */
const NOW = Date.UTC(2026, 11, 27, 12);
const TOMORROW_2 = Date.UTC(2026, 11, 28, 2);
const DAILY: ScheduleDto = { every: 'days', days: [1, 2, 3, 4, 5, 6, 7], at: '02:00' };

interface Opts {
  trigger?: TriggerDto | null;
  data?: Partial<TriggersDto>;
  connectionId?: string;
}

async function setup(opts: Opts = {}) {
  const t = opts.trigger ?? null;
  const api = {
    ...scheduleApi(triggers(t ? [t] : [], { timeZone: 'UTC', ...opts.data })),
    triggerCreate: vi.fn(async (_ws: string, _input: TriggerInput) => trigger(9)),
    triggerDelete: vi.fn(async () => {}),
    triggerRunNow: vi.fn(async () => {}),
    triggerPreview: vi.fn(async (_ws: string, _s: ScheduleDto) => TOMORROW_2),
    confirmAction: vi.fn(async () => true),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w1', connectionId: opts.connectionId } as never]);
  await TestBed.inject(SchedulesService).open('w1');
  const fixture = TestBed.createComponent(ScheduleDialogComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.componentRef.setInput('workspaceName', 'Proj');
  fixture.componentRef.setInput('trigger', t);
  const out = { closed: 0 };
  fixture.componentInstance.closed.subscribe(() => out.closed++);
  const el = fixture.nativeElement as HTMLElement;
  document.body.appendChild(el);
  /** Run pending timers and promises, then render. */
  const settle = async (ms = 0) => {
    fixture.detectChanges();
    await vi.advanceTimersByTimeAsync(ms);
    fixture.detectChanges();
  };
  await settle();
  const q = <T extends HTMLElement = HTMLElement>(sel: string) => el.querySelector<T>(sel)!;
  const button = (text: string) => [...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === text)!;
  const click = async (text: string) => {
    button(text).click();
    await settle();
  };
  const type = async (label: string, value: string) => {
    const input = q<HTMLInputElement>(`[aria-label="${label}"]`);
    input.value = value;
    input.dispatchEvent(new Event('input'));
    await settle();
  };
  const save = () => button('Save');
  /** A press on one element, released so that the click lands on `target`. */
  const press = async (down: HTMLElement, target: HTMLElement = down) => {
    down.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    target.click();
    await settle();
  };
  const value = (label: string) => q<HTMLInputElement>(`[aria-label="${label}"]`).value;
  const picked = () => [...el.querySelectorAll('[aria-label="When"] [aria-checked="true"]')].map((b) => b.textContent!.trim());
  const text = (sel: string) => el.querySelector(sel)?.textContent?.trim() ?? null;
  return { api, el, out, fixture, q, button, click, press, type, settle, save, value, picked, text };
}

beforeEach(() => vi.useFakeTimers({ now: NOW }));
afterEach(() => {
  vi.useRealTimers();
  document.querySelectorAll('hmx-schedule-dialog').forEach((n) => n.remove());
});

describe('ScheduleDialogComponent', () => {
  it('adds with Every day at 02:00, switched on', async () => {
    const d = await setup();
    expect(d.text('h2')).toBe('Add schedule');
    expect(d.picked()).toEqual(['Every day']);
    expect(d.value('Time')).toBe('02:00');
    await d.type('Name', ' Nightly QA ');
    await d.type('Task', 'Run the tests');
    await d.type('Done when', 'All pass');
    await d.click('Save');
    expect(d.api.triggerCreate).toHaveBeenCalledWith('w1', {
      name: 'Nightly QA', schedule: DAILY, description: 'Run the tests', acceptance: 'All pass', enabled: true,
    });
    expect(d.out.closed).toBe(1);
  });

  it.each([
    ['Weekdays', [1, 2, 3, 4, 5]],
    ['Every day', [1, 2, 3, 4, 5, 6, 7]],
  ])('%s is saved as its days', async (mode, days) => {
    const d = await setup();
    await d.type('Name', 'QA');
    await d.click(mode);
    await d.type('Time', '6:30');
    await d.click('Save');
    expect(d.api.triggerCreate.mock.calls[0][1].schedule).toEqual({ every: 'days', days, at: '06:30' });
  });

  it('Hours is saved as every n hours', async () => {
    const d = await setup();
    await d.type('Name', 'QA');
    await d.click('Hours');
    await d.type('Hours', '4');
    await d.click('Save');
    expect(d.api.triggerCreate.mock.calls[0][1].schedule).toEqual({ every: 'hours', n: 4 });
  });

  it('Days… saves the picked days in week order, and needs one', async () => {
    const d = await setup();
    await d.type('Name', 'QA');
    await d.click('Days…');
    expect(d.save().disabled).toBe(true);
    await d.click('Thu');
    await d.click('Mon');
    await d.click('Save');
    expect(d.api.triggerCreate.mock.calls[0][1].schedule).toEqual({ every: 'days', days: [1, 4], at: '02:00' });
  });

  it.each(['', '0', '169', '1.5', '-1'])('hours %j disables Save', async (n) => {
    const d = await setup();
    await d.type('Name', 'QA');
    await d.click('Hours');
    await d.type('Hours', n);
    expect(d.save().disabled).toBe(true);
  });

  it.each(['', '24:00', '02:60', 'noon'])('time %j disables Save', async (at) => {
    const d = await setup();
    await d.type('Name', 'QA');
    await d.type('Time', at);
    expect(d.save().disabled).toBe(true);
  });

  it('an empty name disables Save', async () => {
    const d = await setup();
    expect(d.save().disabled).toBe(true);
    await d.type('Name', '   ');
    expect(d.save().disabled).toBe(true);
    await d.type('Name', 'QA');
    expect(d.save().disabled).toBe(false);
  });

  it.each([
    [{ every: 'hours', n: 6 } as ScheduleDto, 'Hours'],
    [{ every: 'days', days: [5, 4, 3, 2, 1], at: '06:00' } as ScheduleDto, 'Weekdays'],
    [DAILY, 'Every day'],
    [{ every: 'days', days: [1, 4], at: '06:00' } as ScheduleDto, 'Days…'],
  ])('reopens %j as %s and saves it back', async (schedule, mode) => {
    const d = await setup({ trigger: trigger(1, { schedule, enabled: false }) });
    expect(d.text('h2')).toBe('Edit schedule');
    expect(d.picked()).toEqual([mode]);
    await d.click('Save');
    const sorted = schedule.every === 'days' ? { ...schedule, days: [...schedule.days].sort() } : schedule;
    expect(d.api.triggerUpdate).toHaveBeenCalledWith('w1', 1, {
      name: 'Schedule 1', schedule: sorted, description: 'Do it', acceptance: 'Done', enabled: false,
    });
    expect(d.out.closed).toBe(1);
  });

  it('a change previews the next run after 300 ms', async () => {
    const d = await setup();
    await d.settle(300);
    expect(d.api.triggerPreview).toHaveBeenCalledTimes(1);
    await d.type('Time', '03:00');
    await d.settle(299);
    expect(d.api.triggerPreview).toHaveBeenCalledTimes(1);
    await d.settle(1);
    expect(d.api.triggerPreview).toHaveBeenLastCalledWith('w1', { ...DAILY, at: '03:00' });
    expect(d.text('.next')).toBe('Next: tomorrow 02:00, this Mac’s time');
  });

  it('a remote workspace says the server’s time', async () => {
    const d = await setup({ connectionId: 'r1' });
    await d.settle(300);
    expect(d.text('.next')).toBe('Next: tomorrow 02:00, the server’s time');
  });

  it('a stale preview never replaces a newer one', async () => {
    const d = await setup();
    let late!: (ms: number) => void;
    d.api.triggerPreview.mockImplementationOnce(() => new Promise<number>((r) => (late = r)));
    await d.settle(300);
    await d.type('Time', '03:00');
    await d.settle(300);
    late(Date.UTC(2027, 0, 12, 6));
    await d.settle();
    expect(d.text('.next')).toBe('Next: tomorrow 02:00, this Mac’s time');
  });

  it('an unchanged schedule shows its own next run, one that is off shows none', async () => {
    const d = await setup({ trigger: trigger(1, { nextRunMs: Date.UTC(2026, 11, 27, 18) }) });
    await d.settle(300);
    expect(d.text('.next')).toBe('Next: today 18:00, this Mac’s time');
    expect(d.api.triggerPreview).not.toHaveBeenCalled();
    TestBed.resetTestingModule();
    const off = await setup({ trigger: trigger(1, { enabled: false, nextRunMs: null }) });
    await off.type('Time', '03:00');
    await off.settle(300);
    expect(off.text('.next')).toBeNull();
  });

  it('a command error shows in the form, which stays open with its text', async () => {
    const d = await setup();
    d.api.triggerCreate.mockRejectedValue('name is taken');
    await d.type('Name', 'QA');
    await d.click('Save');
    expect(d.text('[role="alert"]')).toBe('name is taken');
    expect(d.value('Name')).toBe('QA');
    expect(d.out.closed).toBe(0);
    expect(d.save().disabled).toBe(false);
  });

  it('while saving, buttons are disabled and a second submit does nothing', async () => {
    const d = await setup();
    d.api.triggerCreate.mockImplementation(() => new Promise<TriggerDto>(() => {}));
    await d.type('Name', 'QA');
    await d.click('Save');
    expect(d.save().disabled).toBe(true);
    expect(d.button('Cancel').disabled).toBe(true);
    d.q('form').dispatchEvent(new Event('submit', { cancelable: true }));
    d.q('form').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await d.press(d.el);
    expect(d.api.triggerCreate).toHaveBeenCalledTimes(1);
    expect(d.out.closed).toBe(0);
  });

  it('warns when unattended, asking again as it opens', async () => {
    const d = await setup({ data: { unattended: true } });
    expect(d.api.triggerList).toHaveBeenCalledTimes(2);
    expect(d.text('.warn')).toBe('Runs commands without asking and merges by itself (your board settings).');
  });

  it('does not warn otherwise', async () => {
    const d = await setup();
    expect(d.text('.warn')).toBeNull();
  });

  it('Run now and Delete… are there only when editing', async () => {
    const d = await setup();
    expect(d.button('Run now')).toBeUndefined();
    expect(d.button('Delete…')).toBeUndefined();
  });

  it('Run now runs the saved schedule, and is off with unsaved edits', async () => {
    const d = await setup({ trigger: trigger(1) });
    await d.type('Name', 'Other');
    expect(d.button('Run now').disabled).toBe(true);
    await d.type('Name', 'Schedule 1');
    await d.click('Run now');
    expect(d.api.triggerRunNow).toHaveBeenCalledWith('w1', 1);
    expect(d.out.closed).toBe(1);
  });

  it('a Run now error shows in the form', async () => {
    const d = await setup({ trigger: trigger(1) });
    d.api.triggerRunNow.mockRejectedValue('T-9 is not done yet');
    await d.click('Run now');
    expect(d.text('[role="alert"]')).toBe('T-9 is not done yet');
    expect(d.out.closed).toBe(0);
  });

  it('Delete… asks first', async () => {
    const d = await setup({ trigger: trigger(1) });
    d.api.confirmAction.mockResolvedValueOnce(false);
    await d.click('Delete…');
    expect(d.api.triggerDelete).not.toHaveBeenCalled();
    await d.click('Delete…');
    expect(d.api.confirmAction).toHaveBeenLastCalledWith('Delete the schedule “Schedule 1”? Its tickets stay.', 'Delete');
    expect(d.api.triggerDelete).toHaveBeenCalledWith('w1', 1);
    expect(d.out.closed).toBe(1);
  });

  it('starts in Name, keeps Tab inside, and Esc closes', async () => {
    const d = await setup();
    expect(document.activeElement).toBe(d.q('[aria-label="Name"]'));
    const tab = (from: HTMLElement, shiftKey = false) => {
      from.focus();
      const e = new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true });
      from.dispatchEvent(e);
      return document.activeElement;
    };
    const first = d.q('[aria-label="Name"]');
    const last = d.button('Cancel');
    expect(tab(last)).toBe(first);
    expect(tab(first, true)).toBe(last);
    expect(tab(d.q('form'), true)).toBe(last);
    const esc = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    document.dispatchEvent(esc);
    expect(esc.defaultPrevented).toBe(true);
    expect(d.out.closed).toBe(1);
  });

  it('leaves an Esc that something above already took', async () => {
    const d = await setup();
    const esc = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    esc.preventDefault();
    document.dispatchEvent(esc);
    expect(d.out.closed).toBe(0);
  });

  it('Cancel and the backdrop close', async () => {
    const d = await setup();
    await d.click('Cancel');
    await d.press(d.el);
    expect(d.out.closed).toBe(2);
  });

  it('a drag that began in the form and ended on the backdrop keeps the form', async () => {
    const d = await setup();
    await d.press(d.el);
    expect(d.out.closed).toBe(1);
    await d.press(d.q('textarea'), d.el);
    expect(d.out.closed).toBe(1);
  });

  it('drops the old preview as soon as the schedule changes', async () => {
    const d = await setup();
    await d.settle(300);
    expect(d.text('.next')).not.toBeNull();
    await d.type('Time', '03:00');
    expect(d.text('.next')).toBeNull();
  });

  it('a remote whose zone has no name claims none', async () => {
    const d = await setup({ connectionId: 'r1', data: { timeZone: null }, trigger: trigger(1, { nextRunMs: Date.now() + 3_600_000 }) });
    expect(d.text('.next')).toMatch(/^Next: (today|tomorrow) \d\d:\d\d$/);
  });

  it('saving keeps a switch flipped since the form opened', async () => {
    const d = await setup({ trigger: trigger(1) });
    d.api.triggerList.mockResolvedValue(triggers([trigger(1, { enabled: false })]));
    await TestBed.inject(SchedulesService).refetch();
    await d.type('Name', 'Other');
    await d.click('Save');
    expect(d.api.triggerUpdate).toHaveBeenCalledWith('w1', 1, expect.objectContaining({ enabled: false }));
  });
});
