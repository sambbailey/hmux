import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { AgentDto } from './api.service';
import { ChatFooterComponent } from './chat-footer.component';

@Component({ imports: [ChatFooterComponent], template: `<hmx-chat-footer [agent]="agent()" />` })
class Host {
  agent = signal<AgentDto>({ id: 'a1', name: 'Claude', status: 'idle', kind: 'acp' });
}

async function setup(pct: number | null | undefined, kind: AgentDto['kind'] = 'acp') {
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set({ id: 'a1', name: 'Claude', status: 'idle', kind, contextPct: pct });
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  return { f, el, pill: () => el.querySelector<HTMLElement>('.ctx') };
}

describe('ChatFooterComponent', () => {
  it('shows percent, label and aria-label like the usage meter gauge', async () => {
    const { pill, el } = await setup(28);
    expect(pill()!.classList).toContain('hmx-pill');
    expect(pill()!.querySelector('.pct')!.textContent).toBe('28%');
    expect(pill()!.querySelector('.label')!.textContent).toBe('Context');
    expect(pill()!.getAttribute('aria-label')).toBe('Context window: 28% used');
    expect(pill()!.getAttribute('title')).toBe('Context window: 28% used');
    expect(el.querySelectorAll('.ctx svg.ring').length).toBe(1);
    expect(pill()!.querySelector('.fill')!.getAttribute('stroke-dasharray')).toMatch(/^10\.5\d /);
  });

  it('levels: ok, warn from 70, crit from 90', async () => {
    const lvl = async (p: number) => (await setup(p)).pill()!.dataset['level'];
    expect(await lvl(69)).toBe('ok');
    expect(await lvl(70)).toBe('warn');
    expect(await lvl(89)).toBe('warn');
    expect(await lvl(90)).toBe('crit');
  });

  it('0% is shown', async () => {
    expect((await setup(0)).pill()!.querySelector('.pct')!.textContent).toBe('0%');
  });

  it('hidden until a usage is reported', async () => {
    expect((await setup(null)).pill()).toBeNull();
    expect((await setup(undefined)).pill()).toBeNull();
  });

  it('only for acp tabs', async () => {
    expect((await setup(28, 'claude')).pill()).toBeNull();
  });
});
