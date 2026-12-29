import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { AgentKindListComponent } from './agent-kind-list.component';
import { AgentId, NewAgentKind } from './api.service';

@Component({
  imports: [AgentKindListComponent],
  template: `<hmx-agent-kind-list [agents]="agents()" [simulators]="simulators()" (pick)="picked.push($event)" (simulator)="picked.push('sim')" (addAgent)="picked.push('add')" />`,
})
class Host {
  picked: (NewAgentKind | 'sim' | 'add')[] = [];
  agents = signal<AgentId[]>(['claude', 'codex', 'grok']);
  simulators = signal(false);
}

async function setup(agents: AgentId[] = ['claude', 'codex', 'grok'], simulators = false) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.agents.set(agents);
  f.componentInstance.simulators.set(simulators);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const list = () => el.querySelector<HTMLElement>('hmx-agent-kind-list')!;
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.row'));
  const key = async (k: string) => {
    list().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, settle, list, rows, key, host: f.componentInstance };
}

describe('AgentKindListComponent', () => {
  it('renders the four kinds with captions', async () => {
    const { rows } = await setup();
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Claude', 'Codex', 'Grok Build', 'Terminal']);
    expect(rows().map((r) => r.querySelector('.sub')!.textContent)).toEqual(['Chat view', 'Agent CLI', 'Agent CLI', 'Plain shell']);
  });

  it.each<[AgentId[], boolean, string[], string[]]>([
    [['codex'], false, ['Codex', 'Terminal', 'Add agent…'], ['codex', 'shell', 'add']],
    [['codex'], true, ['Codex', 'Terminal', 'Simulator', 'Add agent…'], ['codex', 'shell', 'sim', 'add']],
    [['claude', 'grok'], false, ['Claude', 'Grok Build', 'Terminal', 'Add agent…'], ['acp', 'grok', 'shell', 'add']],
    [['claude', 'codex', 'grok'], true, ['Claude', 'Codex', 'Grok Build', 'Terminal', 'Simulator'], ['acp', 'codex', 'grok', 'shell', 'sim']],
    [[], false, ['Terminal', 'Add agent…'], ['shell', 'add']],
  ])('with %j added (simulators: %s) offers those, by mouse and by keyboard', async (agents, sims, labels, picks) => {
    const { rows, key, host, settle } = await setup(agents, sims);
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(labels);
    expect(rows().map((r) => r.classList.contains('active'))).toEqual(labels.map((_, i) => i === 0));
    for (const _ of labels) {
      await key('Enter');
      await key('ArrowDown');
    }
    expect(host.picked).toEqual(picks);
    expect(rows()[0].classList).toContain('active');
    host.picked = [];
    for (const r of rows()) r.click();
    await settle();
    expect(host.picked).toEqual(picks);
  });

  it('a row that goes away leaves a row selected', async () => {
    const { f, key, rows, settle, host } = await setup(['claude', 'codex']);
    await key('ArrowUp');
    f.componentInstance.agents.set(['codex']);
    await settle();
    expect(rows().filter((r) => r.classList.contains('active')).length).toBe(1);
    await key('Enter');
    expect(host.picked).toEqual(['add']);
  });

  it('has Claude active by default', async () => {
    const { rows } = await setup();
    expect(rows().map((r) => r.classList.contains('active'))).toEqual([true, false, false, false]);
  });

  it('click on Terminal emits shell', async () => {
    const { rows, settle, host } = await setup();
    rows()[3].click();
    await settle();
    expect(host.picked).toEqual(['shell']);
  });

  it('ArrowDown then Enter emits codex', async () => {
    const { key, host } = await setup();
    await key('ArrowDown');
    await key('Enter');
    expect(host.picked).toEqual(['codex']);
  });

  it('ArrowUp from the first row wraps to Terminal', async () => {
    const { key, rows, host } = await setup();
    await key('ArrowUp');
    expect(rows()[3].classList).toContain('active');
    await key('Enter');
    expect(host.picked).toEqual(['shell']);
  });
});
