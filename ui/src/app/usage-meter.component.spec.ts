import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { HmuxApi, type AgentId, type AgentLimitsDto, type UsageDto, type UsageStatusDto, type UsageVerdictDto } from './api.service';
import type { HarnessId } from './harness';
import { forecast, limitGauges } from './usage';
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
  template: `<hmx-usage-meter [usage]="usage()" [limits]="limits()" [agent]="agent()" [added]="added()" [status]="status()" [every]="every()" [remote]="remote()" [now]="now" (history)="history = history + 1" /><button class="outside">x</button>`,
})
class Host {
  usage = signal<UsageDto | null>(sample());
  limits = signal<AgentLimitsDto[]>([]);
  added = signal<AgentId[]>(['claude', 'codex', 'grok']);
  agent = signal<HarnessId | null>(null);
  every = signal<Partial<Record<HarnessId | 'claude', number>> | null>(null);
  remote = signal(false);
  status = signal<UsageStatusDto | null>(null);
  now = NOW;
  history = 0;
}

async function setup(u: UsageDto | null = sample(), apiOver: Record<string, unknown> = {}) {
  const api = {
    refreshUsage: vi.fn(async () => {}),
    refreshAgentLimits: vi.fn(async () => {}),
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

/** Usage history as far as the meter reads it: the two verdicts. */
const verdicts = (sessionVerdict: UsageVerdictDto | undefined, verdict: UsageVerdictDto = { kind: 'notEnoughData' }) => ({
  getUsageHistory: vi.fn(async () => ({ nowMs: NOW, recording: true, recordingSinceMs: 1, thisWeek: null, lastWeek: null, verdict, sessionVerdict, fiveHourPct: null })),
});
const SESSION_END = NOW + 72 * MIN;
const WEEK_END = new Date(2026, 10, 30, 9, 0).getTime();

describe('UsageMeterComponent forecast', () => {
  const row = (t: Awaited<ReturnType<typeof setup>>, key: string) => t.card()!.querySelector<HTMLElement>(`.row[data-key="${key}"]`)!;

  it('on pace: a faded bar and a line in the card, the title bar as it was', async () => {
    const t = await setup(sample(), verdicts({ kind: 'onPace', projectedPct: 77.6, resetsAtMs: SESSION_END }, { kind: 'onPace', projectedPct: 90, resetsAtMs: WEEK_END }));
    await t.settle();
    expect(t.pill()!.querySelector('.out')).toBeNull();
    expect(t.pill()!.getAttribute('aria-label')).toContain('in 1h 12m, On pace for 80%');
    t.pill()!.click();
    await t.settle();
    expect(row(t, 'session').querySelector('.forecast')!.textContent).toBe('On pace for 80%');
    expect(row(t, 'session').querySelector<HTMLElement>('.bar-ahead')!.style.width).toBe('80%');
    expect(row(t, 'session').querySelector<HTMLElement>('.bar-fill')!.style.width).toBe('26%');
    expect(row(t, 'week').querySelector('.forecast')!.textContent).toBe('On pace for 90%');
  });

  it('running out early: the title bar says when, in place of the word Session', async () => {
    const t = await setup(sample(), verdicts({ kind: 'hitsLimit', atMs: NOW + 30 * MIN, resetsAtMs: SESSION_END }));
    await t.settle();
    const session = t.pill()!.querySelector<HTMLElement>('.gauge[data-key="session"]')!;
    expect(session.querySelector('.out')!.textContent).toBe('out ~21:15');
    expect(session.querySelector('.label')).toBeNull();
    // Kept on a narrow title bar, though the week is fuller.
    expect(session.classList).toContain('top');
    t.pill()!.click();
    await t.settle();
    expect(row(t, 'session').querySelector('.forecast.warn')!.textContent).toBe('Runs out ~21:15, 35m early');
    expect(row(t, 'session').querySelector<HTMLElement>('.bar-ahead.warn')!.style.width).toBe('100%');
    expect(row(t, 'week').querySelector('.forecast')).toBeNull();
  });

  it('a week running out stays in the card', async () => {
    const t = await setup(sample(), verdicts(undefined, { kind: 'hitsLimit', atMs: NOW + 30 * HOUR, resetsAtMs: NOW + 57 * HOUR }));
    await t.settle();
    expect(t.pill()!.querySelector('.out')).toBeNull();
    t.pill()!.click();
    await t.settle();
    expect(row(t, 'week').querySelector('.forecast')!.textContent).toBe('Runs out ~Mon 02:45, 1d 2h early');
    expect(row(t, 'session').querySelector('.forecast, .bar-ahead')).toBeNull();
  });

  it('shows only the week when Claude has no 5-hour limit', async () => {
    const t = await setup(sample({ fiveHour: null }), verdicts({ kind: 'hitsLimit', atMs: NOW + 30 * MIN, resetsAtMs: SESSION_END }));
    await t.settle();
    expect([...t.pill()!.querySelectorAll<HTMLElement>('.gauge')].map((g) => g.dataset['key'])).toEqual(['week']);
    expect(t.pill()!.querySelector('.out, .sep')).toBeNull();
    t.pill()!.click();
    await t.settle();
    expect(row(t, 'week')).not.toBeNull();
    expect(row(t, 'session')).toBeNull();
  });

  it('early in a window it shows the usual end, never red', async () => {
    const t = await setup(sample(), verdicts({ kind: 'usual', projectedPct: 55.4, resetsAtMs: SESSION_END }));
    await t.settle();
    t.pill()!.click();
    await t.settle();
    expect(row(t, 'session').querySelector('.forecast')!.textContent).toBe('Usually ends around 55%');
    expect(row(t, 'session').querySelector('.forecast.warn, .forecast.crit')).toBeNull();
    expect(row(t, 'session').querySelector<HTMLElement>('.bar-ahead')!.style.width).toBe('55%');
  });

  it('never rounds below what is used, and says a close run-out exactly', () => {
    const at = (min: number) => forecast({ kind: 'hitsLimit', atMs: NOW + min * MIN, resetsAtMs: SESSION_END }, NOW)!.out;
    expect(forecast({ kind: 'onPace', projectedPct: 52.2, resetsAtMs: SESSION_END }, NOW, 52)!.pct).toBe(52);
    expect(at(9)).toBe('20:47');
    // 21:38 rounds to 21:45, still before the 21:50 reset; 21:49 would round past it.
    expect(at(60)).toBe('~21:45');
    expect(at(71)).toBe('~21:45');
  });

  it('colours a run-out by how much of the window it loses', () => {
    const level = (earlyMin: number) =>
      forecast({ kind: 'hitsLimit', atMs: SESSION_END - earlyMin * MIN, resetsAtMs: SESSION_END + 0 }, SESSION_END - 290 * MIN)!.level;
    // SESSION_END is 21:50, so these run out on the quarter hour: 20, 35, 95 min early.
    expect([level(20), level(35), level(95)]).toEqual(['ok', 'warn', 'crit']);
    const week = (hours: number) =>
      forecast({ kind: 'hitsLimit', atMs: WEEK_END - hours * HOUR, resetsAtMs: WEEK_END }, WEEK_END - 6 * 24 * HOUR, 0, 7 * 24 * HOUR)!.level;
    expect([week(10), week(30), week(60)]).toEqual(['ok', 'warn', 'crit']);
  });

  it('old usage has no forecast, and a new reading asks again', async () => {
    const api = verdicts({ kind: 'hitsLimit', atMs: NOW + 30 * MIN, resetsAtMs: SESSION_END });
    const t = await setup(sample({ observedMs: NOW - 7 * HOUR }), api);
    await t.settle();
    expect(t.pill()!.querySelector('.out')).toBeNull();
    api.getUsageHistory.mockClear();
    t.f.componentInstance.usage.set(sample());
    await t.settle();
    await t.settle();
    expect(api.getUsageHistory).toHaveBeenCalledTimes(1);
    expect(t.pill()!.querySelector('.out')).not.toBeNull();
  });
});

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

describe('UsageMeterComponent follows the open tab', () => {
  const DAY = 24 * HOUR;
  const codex: AgentLimitsDto = { agent: 'codex', plan: 'Go', windows: [{ minutes: 43_200, pct: 2, resetsAt: sec(NOW + 30 * DAY) }], observedMs: NOW - 3 * MIN };
  const grok: AgentLimitsDto = { agent: 'grok', plan: 'Premium', windows: [{ minutes: 10_080, pct: 92.6, resetsAt: sec(NOW + 2 * DAY) }], observedMs: NOW };
  const open = async (agent: HarnessId | null, limits = [codex, grok], u: UsageDto | null = sample()) => {
    const t = await setup(u);
    t.f.componentInstance.limits.set(limits);
    t.f.componentInstance.agent.set(agent);
    await t.settle();
    t.pill()?.click();
    await t.settle();
    return t;
  };
  const text = (e: Element | null) => e?.textContent?.replace(/\s+/g, ' ').trim();
  const others = (t: Awaited<ReturnType<typeof setup>>) => [...t.card()!.querySelectorAll('.other')].map(text);

  it('a Codex tab shows the Codex account, with the others under it', async () => {
    const t = await open('codex');
    expect(text(t.pill())).toBe('2%Month');
    expect(t.pill()!.getAttribute('aria-label')).toContain('Codex plan usage. Month · 30-day window: 2% used, resets 28 Dec');
    expect(text(t.card()!.querySelector('.head'))).toBe('CodexGo');
    expect(others(t)).toEqual(['Claude26% Session · 71% Week', 'Grok Build93% Week']);
    expect(text(t.card()!.querySelector('.fresh'))).toBe('Updated 3m ago');
  });

  it('leaves out agents that are not added, but an open tab still shows its own', async () => {
    const t = await open('codex');
    t.f.componentInstance.added.set(['grok']);
    await t.settle();
    expect(text(t.pill())).toBe('2%Month');
    expect(others(t)).toEqual(['Grok Build93% Week']);
  });

  it('a Claude tab keeps its own, and lists only agents that report limits', async () => {
    const t = await open(null, [grok]);
    expect(text(t.pill())).toBe('26%Session71%Week');
    expect(others(t)).toEqual(['Grok Build93% Week']);
    expect(t.card()!.querySelector('.other-use .crit')).toBeTruthy();
  });

  it("another agent's week has no Claude history or forecast", async () => {
    const t = await open('grok');
    const week = t.card()!.querySelector<HTMLElement>('.row[data-key="week"]')!;
    expect(week.getAttribute('role')).toBeNull();
    week.click();
    expect(t.f.componentInstance.history).toBe(0);
    expect(week.querySelector('.forecast')).toBeNull();
  });

  it('is hidden in a tab whose agent reports nothing, and works without Claude usage', async () => {
    expect((await open('codex', [])).pill()).toBeNull();
    TestBed.resetTestingModule();
    expect((await open('codex', [grok])).pill()).toBeNull();
    TestBed.resetTestingModule();
    expect(text((await open('grok', [grok], null)).pill())).toBe('93%Week');
  });

  it('refresh asks the open agent', async () => {
    const t = await open('grok');
    t.card()!.querySelector<HTMLButtonElement>('.refresh')!.click();
    await t.settle();
    expect(t.api.refreshAgentLimits).toHaveBeenCalledWith('grok');
    expect(t.api.refreshUsage).not.toHaveBeenCalled();
  });

  it('names windows by their length', () => {
    const label = (minutes: number | null) => limitGauges({ ...codex, windows: [{ minutes, pct: 1, resetsAt: null }] }, NOW)[0].label;
    expect([300, 1440, 4320, 10_080, 43_200, null].map(label)).toEqual(['Session', 'Day', '3 days', 'Week', 'Month', 'Limit']);
  });
});

describe('UsageMeterComponent on Overview', () => {
  const limit = (agent: 'codex' | 'grok', pct: number): AgentLimitsDto => ({ agent, plan: 'Plus', windows: [{ pct, resetsAt: sec(NOW + 90 * MIN), minutes: 300 }, { pct: 12, resetsAt: sec(NOW + 90 * HOUR), minutes: 10_080 }], observedMs: NOW - 10_000 }) as AgentLimitsDto;
  const at = (pct: number) => sample({ fiveHour: { pct, resetsAt: sec(NOW + 72 * MIN) } });
  async function every(u: UsageDto | null, limits: AgentLimitsDto[], counts: Partial<Record<HarnessId | 'claude', number>>, api: Record<string, unknown> = {}) {
    const t = await setup(u, api);
    t.f.componentInstance.limits.set(limits);
    t.f.componentInstance.every.set(counts);
    await t.settle();
    const figures = () => [...t.pill()!.querySelectorAll<HTMLElement>('.gauge')].map((g) => [g.dataset['account'], g.querySelector('.pct')!.textContent, g.dataset['level']]);
    return { ...t, figures };
  }

  it('one figure per account, never added together', async () => {
    const t = await every(at(48), [limit('codex', 22)], { claude: 3, codex: 1 });
    expect(t.figures()).toEqual([['claude', '48%', 'ok'], ['codex', '22%', 'ok']]);
    expect(t.pill()!.querySelectorAll('.ic').length).toBe(2);
    expect(t.pill()!.querySelectorAll('hmx-gauge-ring').length).toBe(2);
    expect(t.pill()!.textContent).not.toContain('70%');
    expect(t.pill()!.getAttribute('aria-label')).toContain('Claude');
    expect(t.pill()!.getAttribute('aria-label')).toContain('Codex');
  });

  it('leaves out an account no agent here uses, but never Claude', async () => {
    const t = await every(at(48), [limit('codex', 22), limit('grok', 5)], { grok: 1 });
    expect(t.figures().map((x) => x[0])).toEqual(['claude', 'grok']);
  });

  it('colours each account by itself', async () => {
    for (const [pct, level] of [[69, 'ok'], [70, 'warn'], [90, 'crit']] as const) {
      const t = await every(at(20), [limit('codex', pct)], { codex: 1 });
      expect(t.figures()).toEqual([['claude', '20%', 'ok'], ['codex', `${pct}%`, level]]);
      TestBed.resetTestingModule();
    }
  });

  it('says when Claude’s session runs out; the others have no forecast', async () => {
    const t = await every(at(48), [limit('codex', 95)], { codex: 1 }, verdicts({ kind: 'hitsLimit', atMs: NOW + 30 * MIN, resetsAtMs: SESSION_END }));
    expect([...t.pill()!.querySelectorAll('.out')].map((o) => o.textContent)).toEqual(['out ~21:15']);
    t.pill()!.click();
    await t.settle();
    expect(t.card()!.querySelectorAll('.account[data-account="claude"] .forecast').length).toBe(1);
    expect(t.card()!.querySelectorAll('.account[data-account="codex"] .forecast').length).toBe(0);
  });

  it('uses the week’s figure when Claude has no 5-hour limit', async () => {
    const t = await every(sample({ fiveHour: null }), [], { claude: 1 }, verdicts({ kind: 'hitsLimit', atMs: NOW + 30 * MIN, resetsAtMs: SESSION_END }));
    expect(t.figures().map((f) => f.slice(0, 2))).toEqual([['claude', '71%']]);
    expect(t.pill()!.querySelector('.out')).toBeNull();
  });

  it('the card has each account’s windows and agents, and says which machine', async () => {
    const t = await every(at(48), [limit('codex', 22)], { claude: 3, codex: 1 });
    t.pill()!.click();
    await t.settle();
    const accounts = [...t.card()!.querySelectorAll<HTMLElement>('.account')];
    expect(accounts.map((a) => a.querySelectorAll('.row').length)).toEqual([2, 2]);
    expect(accounts[0].textContent).toContain('3 agents');
    expect(accounts[1].textContent).toContain('1 agent');
    expect(accounts[1].querySelector('.resets')!.textContent).toContain('1h 30m');
    expect(t.card()!.querySelector('.others')).toBeNull();
    expect(t.card()!.textContent).not.toContain('This Mac');
    t.f.componentInstance.remote.set(true);
    await t.settle();
    expect(t.card()!.textContent).toContain('This Mac');
  });

  it('refresh asks every account shown', async () => {
    const t = await every(at(48), [limit('codex', 22), limit('grok', 1)], { codex: 1 });
    t.pill()!.click();
    await t.settle();
    t.card()!.querySelector<HTMLElement>('.refresh')!.click();
    await t.settle();
    expect(t.api.refreshUsage).toHaveBeenCalledTimes(1);
    expect(t.api.refreshAgentLimits.mock.calls).toEqual([['codex']]);
  });

  it('shows Codex alone when Claude’s usage is not known', async () => {
    const t = await every(null, [limit('codex', 22)], { codex: 1 });
    expect(t.figures()).toEqual([['codex', '22%', 'ok']]);
  });
});
