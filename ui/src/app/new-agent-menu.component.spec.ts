import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { NewAgentMenuComponent } from './new-agent-menu.component';
import { NewAgentKind } from './api.service';

@Component({
  imports: [NewAgentMenuComponent],
  template: `<hmx-new-agent-menu (pick)="picked.push($event)" />`,
})
class Host {
  picked: NewAgentKind[] = [];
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

  it('menu_offers_claude_cursor_claude_code_terminal', async () => {
    const { panel, rows, open } = await setup();
    await open();
    expect(panel()!.querySelector('.head')!.textContent).toBe('Agents');
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Claude', 'Cursor', 'Claude Code', 'Terminal']);
    expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌥⌘T', '', '⌘T', '⇧⌘T']);
    expect(rows()[0].querySelector('svg.ic-claude')).not.toBeNull();
    expect(rows()[0].querySelector('.ic-term')).toBeNull();
    expect(rows()[0].querySelector('.hmx-tag')).toBeNull();
    expect(rows()[1].querySelector('svg.ic-cursor')).not.toBeNull();
    expect(rows()[1].querySelector('svg.ic-claude')).toBeNull();
    expect(rows()[2].querySelector('svg.ic-claude')).not.toBeNull();
    expect(rows()[2].querySelector('.ic-term')).not.toBeNull();
    expect(rows()[3].querySelector('svg.ic-shell')).not.toBeNull();
  });

  it('opens with Claude Code highlighted, so Enter still starts one', async () => {
    const { panel, open, settle, host, rows } = await setup();
    await open();
    expect(rows()[2].classList).toContain('active');
    panel()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await settle();
    expect(host.picked).toEqual(['claude']);
  });

  it('picks the Claude (ACP) tab', async () => {
    const { rows, open, settle, host } = await setup();
    await open();
    rows()[0].click();
    await settle();
    expect(host.picked).toEqual(['acp']);
  });

  it('picks the Cursor tab', async () => {
    const { rows, open, settle, host } = await setup();
    await open();
    rows()[1].click();
    await settle();
    expect(host.picked).toEqual(['cursor']);
  });

  it('click picks the kind and closes', async () => {
    const { rows, open, settle, host, panel } = await setup();
    await open();
    rows()[3].click();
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
