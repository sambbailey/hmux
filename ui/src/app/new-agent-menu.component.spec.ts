import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { NewAgentMenuComponent } from './new-agent-menu.component';
import { AgentKind } from './api.service';

@Component({
  imports: [NewAgentMenuComponent],
  template: `<hmx-new-agent-menu (pick)="picked.push($event)" />`,
})
class Host {
  picked: AgentKind[] = [];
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
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.panel .row'));
  const open = async () => {
    trigger().click();
    await settle();
  };
  return { f, el, settle, trigger, panel, rows, open, host: f.componentInstance };
}

describe('NewAgentMenuComponent', () => {
  it('is closed until the + button is clicked', async () => {
    const { panel, open } = await setup();
    expect(panel()).toBeNull();
    await open();
    expect(panel()).not.toBeNull();
  });

  it('lists Claude Code and Terminal under an Agents heading with shortcuts and our own icons', async () => {
    const { panel, rows, open } = await setup();
    await open();
    expect(panel()!.querySelector('.head')!.textContent).toBe('Agents');
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Claude Code', 'Terminal']);
    expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌘T', '⇧⌘T']);
    expect(rows()[0].querySelector('svg.ic-claude')).not.toBeNull();
    expect(rows()[1].querySelector('svg.ic-shell')).not.toBeNull();
  });

  it('click picks the kind and closes', async () => {
    const { rows, open, settle, host, panel } = await setup();
    await open();
    rows()[1].click();
    await settle();
    expect(host.picked).toEqual(['shell']);
    expect(panel()).toBeNull();
  });

  it('arrows and Enter pick; Escape closes without picking', async () => {
    const { panel, open, settle, host } = await setup();
    const key = async (k: string) => {
      panel()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
      await settle();
    };
    await open();
    await key('ArrowDown');
    await key('Enter');
    expect(host.picked).toEqual(['shell']);
    await open();
    await key('Escape');
    expect(panel()).toBeNull();
    expect(host.picked).toEqual(['shell']);
  });
});
