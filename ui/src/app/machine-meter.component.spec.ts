import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, type MachineStatsDto } from './api.service';
import { MachineMeterComponent } from './machine-meter.component';

const GB = 1024 ** 3;
const sample = (over: Partial<MachineStatsDto> = {}): MachineStatsDto => ({
  cpuPct: 34, cores: 10, memUsedBytes: 22.7 * GB, memTotalBytes: 32 * GB, pressure: 'normal',
  tabs: [{ agentId: 'a1', name: 'Fix usage limit', cpuPct: 18, memBytes: 1.9 * GB }],
  hmux: { cpuPct: 3, memBytes: 0.4 * GB }, other: { cpuPct: 13, memBytes: 20 * GB }, ...over,
});

async function setup(answer: () => Promise<MachineStatsDto | null>) {
  const machineStats = vi.fn(answer);
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { machineStats } }] });
  const f = TestBed.createComponent(MachineMeterComponent);
  const el: HTMLElement = f.nativeElement;
  const pass = async (ms: number) => {
    await vi.advanceTimersByTimeAsync(ms);
    f.detectChanges();
  };
  await pass(0);
  const gauge = (key: string) => {
    const g = el.querySelector<HTMLElement>(`.gauge[data-key='${key}']`)!;
    return { pct: g.querySelector('.pct')!.textContent, bar: g.querySelector<HTMLElement>('.v i')!.style.height, level: g.dataset['level'] };
  };
  return { f, el, machineStats, pass, gauge, btn: () => el.querySelector<HTMLButtonElement>('.btn'), card: () => el.querySelector('.card') };
}

describe('MachineMeterComponent', () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('shows both percents with a bar each', async () => {
    const t = await setup(async () => sample());
    expect(t.gauge('cpu')).toEqual({ pct: '34%', bar: '34%', level: 'ok' });
    expect(t.gauge('mem')).toEqual({ pct: '71%', bar: '71%', level: 'ok' });
    expect(t.btn()!.getAttribute('aria-label')).toBe('This Mac: CPU 34%, memory 71%');
  });

  it('colours memory at once', async () => {
    const t = await setup(async () => sample({ memUsedBytes: 27 * GB }));
    expect(t.gauge('mem')).toMatchObject({ pct: '84%', level: 'warn' });
  });

  it('colours the CPU only after 30 s high, and drops it at the first lower reading', async () => {
    let cpuPct = 88;
    const t = await setup(async () => sample({ cpuPct }));
    await t.pass(25_000);
    expect(t.gauge('cpu')).toMatchObject({ pct: '88%', level: 'ok' });
    await t.pass(5_000);
    expect(t.gauge('cpu').level).toBe('warn');
    cpuPct = 97;
    await t.pass(25_000);
    expect(t.gauge('cpu').level).toBe('warn');
    await t.pass(10_000);
    expect(t.gauge('cpu').level).toBe('crit');
    cpuPct = 40;
    await t.pass(5_000);
    expect(t.gauge('cpu').level).toBe('ok');
  });

  it('starts counting again after the window was hidden', async () => {
    const t = await setup(async () => sample({ cpuPct: 88 }));
    await t.pass(20_000);
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange'));
    await t.pass(60_000);
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    await t.pass(0);
    expect(t.gauge('cpu').level).toBe('ok');
  });

  it('is hidden where the machine cannot be read', async () => {
    const none = await setup(async () => null);
    expect(none.btn()).toBeNull();
    expect(none.el.classList).toContain('hidden');
    TestBed.resetTestingModule();
    const old = await setup(async () => Promise.reject('no such method'));
    expect(old.btn()).toBeNull();
    // Asked again now and then: the server may have been restarting.
    await old.pass(30_000);
    expect(old.machineStats).toHaveBeenCalledTimes(2);
  });

  it('asks again soon for the CPU, then every 5 s, and every 2 s while open', async () => {
    let first = true;
    const t = await setup(async () => {
      const s = sample(first ? { cpuPct: null } : {});
      first = false;
      return s;
    });
    await t.pass(1_000);
    expect(t.machineStats).toHaveBeenCalledTimes(2);
    await t.pass(4_900);
    expect(t.machineStats).toHaveBeenCalledTimes(2);
    await t.pass(100);
    expect(t.machineStats).toHaveBeenCalledTimes(3);
    t.btn()!.click();
    await t.pass(0);
    expect(t.machineStats).toHaveBeenCalledTimes(4);
    await t.pass(2_000);
    expect(t.machineStats).toHaveBeenCalledTimes(5);
  });

  it('asks nothing while the window is hidden, and at once when it is back', async () => {
    const t = await setup(async () => sample());
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange'));
    await t.pass(60_000);
    expect(t.machineStats).toHaveBeenCalledTimes(1);
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    await t.pass(0);
    expect(t.machineStats).toHaveBeenCalledTimes(2);
  });

  it('a click opens the card with each tab; Esc closes it', async () => {
    const t = await setup(async () => sample());
    t.btn()!.click();
    await t.pass(0);
    expect(Array.from(t.card()!.querySelectorAll('tbody th[scope=row]')).map((e) => e.textContent)).toEqual(['Fix usage limit', 'hmux', 'Everything else']);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await t.pass(0);
    expect(t.card()).toBeNull();
  });

  it('a card opened by hover closes after the pointer leaves', async () => {
    const t = await setup(async () => sample());
    t.el.dispatchEvent(new Event('pointerenter'));
    await t.pass(0);
    expect(t.card()).not.toBeNull();
    t.el.dispatchEvent(new Event('pointerleave'));
    await t.pass(200);
    expect(t.card()).toBeNull();
  });

  it('stops asking once it is gone', async () => {
    const t = await setup(async () => sample());
    t.f.destroy();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(t.machineStats).toHaveBeenCalledTimes(1);
  });
});
