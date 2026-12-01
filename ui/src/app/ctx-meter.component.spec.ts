import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { AgentDto } from './api.service';
import { CtxMeterComponent } from './ctx-meter.component';

@Component({ imports: [CtxMeterComponent], template: `<hmx-ctx-meter [agent]="agent()" />` })
class Host {
  agent = signal<AgentDto>({ id: 'a1', name: 'a', status: 'idle', contextPct: 6 });
}

async function setup(pct: number | null | undefined) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set({ id: 'a1', name: 'a', status: 'idle', contextPct: pct });
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  return { f, el, pill: () => el.querySelector<HTMLElement>('.ctx') };
}

describe('CtxMeterComponent', () => {
  it('renders_rounded_percent_and_tooltip', async () => {
    const { pill } = await setup(6.4);
    expect(pill()!.textContent).toContain('6%');
    expect(pill()!.textContent).toContain('Context');
    expect(pill()!.textContent).not.toContain('ctx');
    expect(pill()!.querySelector('hmx-gauge-ring')).toBeTruthy();
    expect(pill()!.getAttribute('title')).toBe('Context window: 6% used');
    expect(pill()!.classList).toContain('hmx-pill');
  });

  it('zero_percent_is_shown', async () => {
    const { pill } = await setup(0);
    expect(pill()!.textContent).toContain('0%');
    expect(pill()!.textContent).toContain('Context');
  });

  it('warn_and_danger_classes', async () => {
    for (const [pct, warn, danger] of [[69, false, false], [70, true, false], [89, true, false], [90, false, true], [100, false, true]] as const) {
      TestBed.resetTestingModule();
      const { pill } = await setup(pct);
      expect(pill()!.classList.contains('warn'), `${pct} warn`).toBe(warn);
      expect(pill()!.classList.contains('danger'), `${pct} danger`).toBe(danger);
    }
  });

  it('is_not_interactive', async () => {
    const { el, pill } = await setup(50);
    expect(el.querySelector('button')).toBeNull();
    expect(pill()!.getAttribute('tabindex')).toBeNull();
    expect(pill()!.getAttribute('role')).toBeNull();
  });

  it('aria_label', async () => {
    const { pill } = await setup(72);
    expect(pill()!.getAttribute('aria-label')).toBe('Context window: 72% used');
  });

  it('follows_a_changing_value', async () => {
    const { f, pill } = await setup(10);
    f.componentInstance.agent.set({ id: 'a1', name: 'a', status: 'idle', contextPct: 91 });
    f.detectChanges();
    await f.whenStable();
    expect(pill()!.textContent).toContain('91%');
    expect(pill()!.classList).toContain('danger');
  });
});
