import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { HmuxApi, type UsageDto, type UsageStatusDto } from './api.service';
import { UsageMeterComponent } from './usage-meter.component';

const NOW = new Date(2026, 10, 28, 20, 38).getTime();
const sec = (ms: number) => Math.floor(ms / 1000);
const MIN = 60_000;
const HOUR = 60 * MIN;

const sample = (over: Partial<UsageDto> = {}): UsageDto => ({
  fiveHour: { pct: 26, resetsAt: sec(NOW + 72 * MIN) },
  sevenDay: { pct: 71, resetsAt: sec(new Date(2026, 10, 30, 9, 0).getTime()) },
  observedMs: NOW - 10_000,
  source: 'statusline',
  ...over,
});

@Component({
  imports: [UsageMeterComponent],
  template: `<hmx-usage-meter [usage]="usage()" [status]="status()" [now]="now" (history)="history = history + 1" /><button class="outside">x</button>`,
})
class Host {
  usage = signal<UsageDto | null>(sample());
  status = signal<UsageStatusDto | null>(null);
  now = NOW;
  history = 0;
}

async function setup(u: UsageDto | null = sample(), apiOver: Record<string, unknown> = {}) {
  const api = {
    refreshUsage: vi.fn(async () => {}),
    setUsageCardOpen: vi.fn(async () => {}),
    ...apiOver,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.usage.set(u);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const host = () => el.querySelector<HTMLElement>('hmx-usage-meter')!;
  const pill = () => el.querySelector<HTMLButtonElement>('.pill');
  const card = () => el.querySelector<HTMLElement>('.card');
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  return { f, el, host, pill, card, settle, api };
}

describe('UsageMeterComponent', () => {
  it('hidden when there is no usage', async () => {
    const t = await setup(null);
    expect(t.host().classList).toContain('hidden');
    expect(t.pill()).toBeNull();
    t.f.componentInstance.usage.set(sample({ fiveHour: null, sevenDay: null }));
    await t.settle();
    expect(t.pill()).toBeNull();
  });

  it('shows a ring, percent and label per window, no reset times', async () => {
    const t = await setup();
    const gauges = Array.from(t.el.querySelectorAll<HTMLElement>('.pill .gauge'));
    expect(gauges.map((g) => [g.querySelector('.pct')!.textContent, g.querySelector('.label')!.textContent])).toEqual([
      ['26%', 'Session'],
      ['71%', 'Week'],
    ]);
    expect(t.el.querySelectorAll('.pill .ring').length).toBe(2);
    expect(t.el.querySelectorAll('.pill .sep').length).toBe(1);
    expect(t.pill()!.textContent).not.toContain('21:50');
    expect(t.pill()!.getAttribute('aria-label')).toContain('5-hour window: 26% used, resets 21:50 · in 1h 12m');
  });

  it('colours by threshold', async () => {
    const t = await setup(sample({ fiveHour: { pct: 70, resetsAt: null }, sevenDay: { pct: 90, resetsAt: null } }));
    const levels = Array.from(t.el.querySelectorAll<HTMLElement>('.pill .gauge')).map((g) => g.dataset['level']);
    expect(levels).toEqual(['warn', 'crit']);
    t.f.componentInstance.usage.set(sample({ fiveHour: { pct: 69, resetsAt: null } }));
    await t.settle();
    expect(t.el.querySelector<HTMLElement>('.pill .gauge')!.dataset['level']).toBe('ok');
  });

  it('ring arc tracks the percent', async () => {
    const t = await setup(sample({ fiveHour: { pct: 50, resetsAt: null }, sevenDay: { pct: 0, resetsAt: null } }));
    const arcs = Array.from(t.el.querySelectorAll('.pill .fill')).map((c) => c.getAttribute('stroke-dasharray'));
    expect(arcs).toEqual(['18.85 37.70', '0.00 37.70']);
  });

  it('click opens the card with bars and reset lines; Esc closes', async () => {
    const t = await setup();
    expect(t.card()).toBeNull();
    t.pill()!.click();
    await t.settle();
    const rows = Array.from(t.card()!.querySelectorAll<HTMLElement>('.row'));
    expect(rows.map((r) => r.querySelector('.title')!.textContent)).toEqual(['Session · 5h window', 'Week']);
    expect(rows.map((r) => r.querySelector('.row-pct')!.textContent)).toEqual(['26%', '71%']);
    expect(rows.map((r) => r.querySelector('.resets')!.textContent)).toEqual([
      'resets 21:50 · in 1h 12m',
      'resets Mon 09:00',
    ]);
    expect(rows[0].querySelector<HTMLElement>('.bar-fill')!.style.width).toBe('26%');
    expect(t.card()!.querySelector('.fresh')!.textContent).toBe('Updated just now · via statusline');
    // Pinned by the click: leaving does not close it.
    t.host().dispatchEvent(new PointerEvent('pointerleave'));
    await new Promise((r) => setTimeout(r, 200));
    await t.settle();
    expect(t.card()).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await t.settle();
    expect(t.card()).toBeNull();
  });

  it('click outside closes; second click toggles shut', async () => {
    const t = await setup();
    t.pill()!.click();
    await t.settle();
    t.el.querySelector<HTMLElement>('.outside')!.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    await t.settle();
    expect(t.card()).toBeNull();
    t.pill()!.click();
    await t.settle();
    t.pill()!.click();
    await t.settle();
    expect(t.card()).toBeNull();
  });

  it('hover opens and leaving closes after a grace period', async () => {
    const t = await setup();
    t.host().dispatchEvent(new PointerEvent('pointerenter'));
    await t.settle();
    expect(t.card()).not.toBeNull();
    t.host().dispatchEvent(new PointerEvent('pointerleave'));
    await new Promise((r) => setTimeout(r, 200));
    await t.settle();
    expect(t.card()).toBeNull();
  });

  it('reset passed shows 0% and "reset"', async () => {
    const t = await setup(sample({ fiveHour: { pct: 91, resetsAt: sec(NOW - MIN) } }));
    expect(t.el.querySelector('.pill .pct')!.textContent).toBe('0%');
    expect(t.el.querySelector<HTMLElement>('.pill .gauge')!.dataset['level']).toBe('ok');
    t.pill()!.click();
    await t.settle();
    expect(t.card()!.querySelector('.row .resets')!.textContent).toBe('reset');
  });

  it('stale data is dimmed with an Updated footer', async () => {
    const t = await setup(sample({ observedMs: NOW - 7 * HOUR + 60_000 }));
    expect(t.pill()!.classList).toContain('stale');
    t.pill()!.click();
    await t.settle();
    expect(t.card()!.querySelector('.fresh')!.textContent).toBe('Updated 13:39');
    expect(t.pill()!.getAttribute('aria-label')).toContain('Updated 13:39');
  });

  it('fresh data is not dimmed', async () => {
    const t = await setup();
    expect(t.pill()!.classList).not.toContain('stale');
  });

  it('opening and closing the card tells the backend (open counts as foreground)', async () => {
    const t = await setup();
    t.pill()!.click();
    await t.settle();
    expect(t.api.setUsageCardOpen).toHaveBeenLastCalledWith(true);
    t.pill()!.click();
    await t.settle();
    expect(t.api.setUsageCardOpen).toHaveBeenLastCalledWith(false);
  });

  it('a resync says again whether the card is open', async () => {
    let resync = () => {};
    const t = await setup(sample(), { onResync: async (cb: () => void) => ((resync = cb), () => {}) });
    t.pill()!.click();
    await t.settle();
    t.api.setUsageCardOpen.mockClear();
    resync();
    expect(t.api.setUsageCardOpen.mock.calls).toEqual([[true]]);
    t.pill()!.click();
    await t.settle();
    t.api.setUsageCardOpen.mockClear();
    resync();
    expect(t.api.setUsageCardOpen.mock.calls).toEqual([[false]]);
  });

  it('hovering the Week row shows the history flyout; clicking it opens the history view', async () => {
    const t = await setup(sample(), { getUsageHistory: vi.fn(async () => ({ nowMs: 1, recording: true, recordingSinceMs: 1, thisWeek: null, lastWeek: null, verdict: { kind: 'notEnoughData' }, fiveHourPct: null })) });
    t.pill()!.click();
    await t.settle();
    expect(t.card()!.querySelector('hmx-usage-history-peek')).toBeNull();
    const week = t.card()!.querySelector<HTMLElement>('.row[data-key="week"]')!;
    const session = t.card()!.querySelector<HTMLElement>('.row[data-key="session"]')!;
    session.dispatchEvent(new Event('pointerenter'));
    await t.settle();
    expect(t.card()!.querySelector('hmx-usage-history-peek')).toBeNull();
    week.dispatchEvent(new Event('pointerenter'));
    await t.settle();
    expect(t.card()!.querySelector('hmx-usage-history-peek')).not.toBeNull();
    expect((t.api as unknown as { getUsageHistory: unknown }).getUsageHistory).toHaveBeenCalledTimes(1);
    t.f.componentInstance.history = 0;
    week.click();
    await t.settle();
    expect(t.f.componentInstance.history).toBe(1);
    expect(t.card()).toBeNull();
  });

  it('the card text wraps even inside the nowrap title bar', async () => {
    const t = await setup();
    t.pill()!.click();
    await t.settle();
    expect(getComputedStyle(t.card()!).whiteSpace).toBe('normal');
  });

  it('↻ Refresh asks for a check; a rejection shows when the next one is', async () => {
    const t = await setup();
    t.pill()!.click();
    await t.settle();
    const btn = () => t.card()!.querySelector<HTMLButtonElement>('button.refresh')!;
    btn().click();
    await new Promise((r) => setTimeout(r));
    await t.settle();
    expect(t.api.refreshUsage).toHaveBeenCalledTimes(1);
    expect(t.card()!.querySelector('.refresh-note')).toBeNull();
    t.api.refreshUsage.mockRejectedValueOnce('next check in 20s');
    btn().click();
    await new Promise((r) => setTimeout(r));
    await t.settle();
    expect(t.card()!.querySelector('.refresh-note')!.textContent).toBe('next check in 20s');
  });

  it('shows the next check while backing off', async () => {
    const t = await setup(sample({ source: 'claude_code' }));
    t.f.componentInstance.status.set({ nextCheckMs: NOW + 4 * MIN + 1_000, backingOff: true });
    t.pill()!.click();
    await t.settle();
    expect(t.card()!.querySelector('.fresh')!.textContent).toBe('Updated just now · via Claude Code · next check in 4m');
  });

  it('a long footer wraps inside the card instead of running out of it', async () => {
    const t = await setup(sample(), {});
    t.f.componentInstance.status.set({ nextCheckMs: NOW + 40_000, backingOff: false } as UsageStatusDto);
    await t.settle();
    t.pill()!.click();
    await t.settle();
    const fresh = t.card()!.querySelector<HTMLElement>('.fresh')!;
    const st = getComputedStyle(fresh);
    // The footer is a flex row in a fixed-width card: without these the text overflows it.
    expect(st.minWidth).toBe('0px');
    expect(st.overflowWrap).toBe('anywhere');
  });
});
