import { TestBed } from '@angular/core/testing';
import { HmuxApi, TriggerDto, TriggersDto } from '../api.service';
import { SchedulesMenuComponent } from './schedules-menu.component';
import { SchedulesService } from './schedules.service';
import { scheduleApi, trigger, triggers } from './schedules.testing';

const LAST = { ticketId: 93, label: 'T-93', ms: 0, reason: null };

async function setup(data: TriggersDto) {
  const api = scheduleApi(data);
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  await TestBed.inject(SchedulesService).open('w1');
  const fixture = TestBed.createComponent(SchedulesMenuComponent);
  const out = { edit: [] as TriggerDto[], add: 0, closed: 0 };
  fixture.componentInstance.edit.subscribe((t) => out.edit.push(t));
  fixture.componentInstance.add.subscribe(() => out.add++);
  fixture.componentInstance.closed.subscribe(() => out.closed++);
  const el = fixture.nativeElement as HTMLElement;
  document.body.appendChild(el);
  fixture.detectChanges();
  await fixture.whenStable();
  const texts = (sel: string) => [...el.querySelectorAll(sel)].map((n) => n.textContent!.trim());
  return { api, el, out, texts };
}

afterEach(() => document.querySelectorAll('hmx-schedules-menu').forEach((n) => n.remove()));

describe('SchedulesMenuComponent', () => {
  it('a row shows name, schedule, last result and next time, with the reason on the result', async () => {
    const { el, texts } = await setup(triggers([
      trigger(1, { name: 'Update dependencies', last: { ...LAST, result: 'needs_you', reason: 'Which version?' } }),
      trigger(2, { enabled: false }),
    ]));
    expect(el.getAttribute('role')).toBe('dialog');
    expect(el.classList).toContain('hmx-pop');
    const [first, second] = [...el.querySelectorAll('.row')];
    expect(first.querySelector('.nm')!.textContent).toBe('Update dependencies');
    expect(first.querySelector('.note')!.textContent).toBe('Mondays at 06:00');
    const result = first.querySelector<HTMLElement>('.last')!;
    expect(result.textContent).toBe('T-93 needs you, so the next run waits');
    expect(result.title).toBe('Which version?');
    expect(result.classList).toContain('need');
    expect(second.classList).toContain('off');
    expect(second.querySelector('.last')).toBeNull();
    expect(texts('.next')[1]).toBe('Off');
  });

  it('a switch changes only enabled', async () => {
    const t = trigger(1);
    const { api, el, out } = await setup(triggers([t]));
    const sw = el.querySelector<HTMLButtonElement>('[role="switch"]')!;
    expect(sw.getAttribute('aria-checked')).toBe('true');
    expect(sw.getAttribute('aria-label')).toBe(t.name);
    sw.click();
    expect(api.triggerUpdate).toHaveBeenCalledWith('w1', 1, {
      name: t.name, schedule: t.schedule, description: 'Do it', acceptance: 'Done', enabled: false,
    });
    expect(out.edit).toEqual([]);
    expect(out.closed).toBe(0);
  });

  it('a row asks to edit it, the footer to add', async () => {
    const { el, out } = await setup(triggers([trigger(1)]));
    el.querySelector<HTMLButtonElement>('.row .main')!.click();
    el.querySelector<HTMLButtonElement>('.foot')!.click();
    expect(out.edit.map((t) => t.id)).toEqual([1]);
    expect(out.add).toBe(1);
  });

  it('says when there are none', async () => {
    const { el } = await setup(triggers([]));
    expect(el.querySelector('.empty')!.textContent!.trim()).toBe('No schedules yet');
    expect(el.querySelector('.foot')!.textContent!.trim()).toBe('Add schedule…');
    expect(el.querySelector('.manual')).toBeNull();
  });

  it('says when new tickets will wait in Backlog', async () => {
    const { el } = await setup(triggers([], { autoStart: false }));
    expect(el.querySelector('.manual')!.textContent!.trim()).toBe('Start tickets automatically is off, so new tickets wait in Backlog.');
  });

  it('takes focus, and asks to close on Esc and on an outside click only', async () => {
    const { el, out } = await setup(triggers([trigger(1)]));
    expect(document.activeElement).toBe(el);
    el.querySelector<HTMLElement>('.row')!.click();
    expect(out.closed).toBe(0);
    document.body.click();
    expect(out.closed).toBe(1);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(out.closed).toBe(2);
  });
});
