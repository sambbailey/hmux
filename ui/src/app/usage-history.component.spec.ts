import { vi } from 'vitest';
import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { HmuxApi, type UsageDto, type UsageHistoryDto } from './api.service';
import { mockUsageHistory } from './mock-api';
import { UsageHistoryComponent } from './usage-history.component';

@Component({ imports: [UsageHistoryComponent], template: `<hmx-usage-history (close)="closes = closes + 1" />` })
class Host {
  closes = 0;
}

async function setup(fixture: (bounds: number[]) => UsageHistoryDto) {
  let changed: ((e: UsageDto) => void) | null = null;
  const api = {
    getUsageHistory: vi.fn(async (b: number[]) => fixture(b)),
    onUsageChanged: vi.fn(async (cb: (e: UsageDto) => void) => {
      changed = cb;
      return () => {};
    }),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  return { f, el, api, emit: () => changed!({} as UsageDto), host: f.componentInstance };
}

const text = (el: HTMLElement, sel: string) => el.querySelector(sel)?.textContent?.replace(/\s+/g, ' ').trim() ?? '';

describe('UsageHistoryComponent', () => {
  it('shows the verdict and the weekly percent', async () => {
    const { el } = await setup((b) => mockUsageHistory('normal', b));
    expect(text(el, '.verdict .pct')).toMatch(/^\d+% used$/);
    expect(text(el, '.verdict .vt')).toMatch(/^On pace for \d+% at reset \(\w{3} \d\d:\d\d\)$/);
    expect(el.querySelector('.verdict')!.getAttribute('data-level')).toBe('ok');
  });

  it('hot fixture shows the limit-hit verdict with crit level', async () => {
    const { el } = await setup((b) => mockUsageHistory('hot', b));
    expect(text(el, '.verdict .vt')).toContain('On pace to hit the limit');
    expect(el.querySelector('.verdict')!.getAttribute('data-level')).toBe('crit');
    expect(el.querySelector('.line.proj')).not.toBeNull();
  });

  it('young history shows the recording message, no chart frame', async () => {
    const { el } = await setup((b) => {
      const d = mockUsageHistory('normal', b);
      return { ...d, thisWeek: { ...d.thisWeek!, points: d.thisWeek!.points.slice(0, 1) }, lastWeek: null, recordingSinceMs: d.nowMs };
    });
    expect(text(el, '.msg')).toBe('Recording started today; the graph fills in as you use Claude');
    expect(el.querySelector('svg.chart')).toBeNull();
  });

  it('not recording shows why', async () => {
    const { el } = await setup((b) => mockUsageHistory('none', b));
    expect(text(el, '.msg')).toBe('History is off (usage meter is off or the history database could not be opened)');
    expect(el.querySelector('svg.chart')).toBeNull();
  });

  it('chart svg has role img and a summary, and a hidden table lists per-day burn', async () => {
    const { el } = await setup((b) => mockUsageHistory('normal', b));
    const svg = el.querySelector('svg.chart')!;
    expect(svg.getAttribute('role')).toBe('img');
    expect(svg.getAttribute('aria-label')).toContain('Weekly usage');
    const rows = el.querySelectorAll('table.sr-only tbody tr');
    expect(rows.length).toBeGreaterThanOrEqual(7);
    expect(el.querySelector('table.sr-only')!.textContent).toContain('no data');
  });

  it('a no-data day renders differently from a zero day', async () => {
    const { el } = await setup((b) => {
      const d = mockUsageHistory('normal', b);
      const days = d.thisWeek!.days.map((x, i) => (i === 0 ? { ...x, burn: 0 } : i === 1 ? { ...x, burn: null } : x));
      return { ...d, thisWeek: { ...d.thisWeek!, days } };
    });
    const days = el.querySelectorAll('.bars .day');
    expect(days[0].classList.contains('zero')).toBe(true);
    expect(days[0].classList.contains('nodata')).toBe(false);
    expect(days[1].classList.contains('nodata')).toBe(true);
    expect(days[1].textContent).toContain('no data');
    expect(el.querySelectorAll('.bars .day.max').length).toBe(1);
  });

  it('5-hour window at crit adds a one-line note, absent below it', async () => {
    const hot = await setup((b) => ({ ...mockUsageHistory('normal', b), fiveHourPct: 96 }));
    expect(text(hot.el, '.note')).toBe('5-hour window is at 96%');
    TestBed.resetTestingModule();
    const calm = await setup((b) => ({ ...mockUsageHistory('normal', b), fiveHourPct: 40 }));
    expect(calm.el.querySelector('.note')).toBeNull();
  });

  it('reloads on usage-changed while open', async () => {
    const { api, emit, f } = await setup((b) => mockUsageHistory('normal', b));
    expect(api.getUsageHistory).toHaveBeenCalledTimes(1);
    emit();
    await f.whenStable();
    expect(api.getUsageHistory).toHaveBeenCalledTimes(2);
  });

  it('close button and backdrop click emit close', async () => {
    const { el, host, f } = await setup((b) => mockUsageHistory('normal', b));
    el.querySelector<HTMLButtonElement>('.close')!.click();
    expect(host.closes).toBe(1);
    (el.querySelector('hmx-usage-history') as HTMLElement).click();
    f.detectChanges();
    expect(host.closes).toBe(2);
  });

  it('uses theme tokens only: no colour literals in the markup', async () => {
    const { el } = await setup((b) => mockUsageHistory('normal', b));
    expect(el.innerHTML).not.toMatch(/#[0-9a-f]{3,8}\b|rgba?\(/i);
  });
});
