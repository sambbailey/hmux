import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { NewAgentMenuComponent } from './new-agent-menu.component';
import { AgentId, NewAgentKind } from './api.service';

@Component({
  imports: [NewAgentMenuComponent],
  template: `<hmx-new-agent-menu [simulators]="simulators()" [agents]="agents()" (addAgent)="adds = adds + 1" (opened)="opens = opens + 1" (pick)="picked.push($event)" (simulator)="asked = asked + 1" />`,
})
class Host {
  picked: NewAgentKind[] = [];
  asked = 0;
  simulators = signal(false);
  agents = signal<AgentId[]>(['claude', 'codex', 'grok']);
  adds = 0;
  opens = 0;
}

async function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const trigger = () => el.querySelector<HTMLButtonElement>('button.new')!;
  const list = () => el.querySelector<HTMLElement>('.panel hmx-agent-kind-list')!;
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.panel .row'));
  const open = async () => {
    trigger().click();
    await settle();
  };
  return { f, el, settle, trigger, panel, list, rows, open, host: f.componentInstance };
}

describe('NewAgentMenuComponent', () => {
  it('is closed until the + button is clicked', async () => {
    const { panel, open } = await setup();
    expect(panel()).toBeNull();
    await open();
    expect(panel()).not.toBeNull();
  });

  it('menu_offers_claude_claude_code_codex_grok_terminal_with_captions', async () => {
    const { panel, rows, open } = await setup();
    await open();
    expect(panel()!.querySelector('.head')).toBeNull();
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Claude', 'Claude Code', 'Codex', 'Grok Build', 'Terminal']);
    expect(rows().map((r) => r.querySelector('.sub')!.textContent)).toEqual(['Chat view', 'In a terminal', 'Agent CLI', 'Agent CLI', 'Plain shell']);
    expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌘T', '⌥⌘T', '⌥⌘C', '⌥⌘G', '⇧⌘T']);
    expect(rows().map((r) => r.querySelectorAll('.hint kbd').length)).toEqual([2, 3, 3, 3, 3]);
    expect(rows()[0].querySelector('svg.ic-claude')).not.toBeNull();
    expect(rows()[1].querySelector('svg.ic-claude')).not.toBeNull();
    expect(rows()[2].querySelector('svg.ic-codex')).not.toBeNull();
    expect(rows()[2].querySelector('svg.ic-claude')).toBeNull();
    expect(rows()[3].querySelector('svg.ic-grok')).not.toBeNull();
    expect(rows()[3].querySelector('svg.ic-claude')).toBeNull();
    expect(rows()[4].querySelector('svg.ic-shell')).not.toBeNull();
  });

  it('simulator_is_the_last_row_where_there_are_simulators', async () => {
    const { rows, open, settle, list, panel, host } = await setup();
    host.simulators.set(true);
    await open();
    expect(rows().length).toBe(6);
    expect(rows()[5].textContent).toContain('Simulator');
    expect(rows()[5].querySelector('hmx-sim-icon')).not.toBeNull();
    expect(rows()[5].querySelector('kbd')).toBeNull();
    for (const key of ['ArrowUp', 'Enter']) list().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
    await settle();
    expect(host.asked).toBe(1);
    expect(host.picked).toEqual([]);
    expect(panel()).toBeNull();
  });

  it('offers the added agents; Add agent… closes it and asks', async () => {
    const { rows, open, settle, panel, host } = await setup();
    host.agents.set(['grok']);
    await open();
    expect(host.opens).toBe(1);
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Grok Build', 'Terminal', 'Add agent…']);
    rows()[2].click();
    await settle();
    expect(host.adds).toBe(1);
    expect(host.picked).toEqual([]);
    expect(panel()).toBeNull();
    expect(host.opens).toBe(1);
  });

  it('opens with Claude (⌘T) highlighted, so Enter starts one', async () => {
    const { list, open, settle, host, rows } = await setup();
    await open();
    expect(rows()[0].classList).toContain('active');
    list().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await settle();
    expect(host.picked).toEqual(['acp']);
  });

  it('picks the Claude (ACP) tab', async () => {
    const { rows, open, settle, host } = await setup();
    await open();
    rows()[0].click();
    await settle();
    expect(host.picked).toEqual(['acp']);
  });

  it('picks the Codex tab', async () => {
    const { rows, open, settle, host } = await setup();
    await open();
    rows()[2].click();
    await settle();
    expect(host.picked).toEqual(['codex']);
  });

  it('picks the Grok Build tab', async () => {
    const { rows, open, settle, host } = await setup();
    await open();
    rows()[3].click();
    await settle();
    expect(host.picked).toEqual(['grok']);
  });

  it('click picks the kind and closes', async () => {
    const { rows, open, settle, host, panel } = await setup();
    await open();
    rows()[4].click();
    await settle();
    expect(host.picked).toEqual(['shell']);
    expect(panel()).toBeNull();
  });

  it('arrows and Enter pick; Escape closes without picking', async () => {
    const { panel, list, open, settle, host } = await setup();
    const key = async (k: string) => {
      list().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
      await settle();
    };
    await open();
    await key('ArrowUp');
    await key('Enter');
    expect(host.picked).toEqual(['shell']);
    await open();
    await key('Escape');
    expect(panel()).toBeNull();
    expect(host.picked).toEqual(['shell']);
  });
});

@Component({ imports: [NewAgentMenuComponent], template: `<hmx-new-agent-menu floating />` })
class FloatingHost {}

describe('NewAgentMenuComponent in the sidebar', () => {
  it('sidebar_menu_is_fixed', async () => {
    const f = TestBed.createComponent(FloatingHost);
    f.detectChanges();
    f.nativeElement.querySelector('button.new').click();
    f.detectChanges();
    await f.whenStable();
    expect(f.nativeElement.querySelector('.panel').style.position).toBe('fixed');
  });
});
