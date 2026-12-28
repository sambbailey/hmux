import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { AgentKindListComponent } from './agent-kind-list.component';
import { NewAgentKind } from './api.service';

@Component({
  imports: [AgentKindListComponent],
  template: `<hmx-agent-kind-list (pick)="picked.push($event)" />`,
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
  const list = () => el.querySelector<HTMLElement>('hmx-agent-kind-list')!;
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.row'));
  const key = async (k: string) => {
    list().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, settle, list, rows, key, host: f.componentInstance };
}

describe('AgentKindListComponent', () => {
  it('renders the five kinds with captions', async () => {
    const { rows } = await setup();
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(['Claude', 'Claude Code', 'Codex', 'Grok Build', 'Terminal']);
    expect(rows().map((r) => r.querySelector('.sub')!.textContent)).toEqual(['Chat view', 'In a terminal', 'Agent CLI', 'Agent CLI', 'Plain shell']);
  });

  it('has Claude active by default', async () => {
    const { rows } = await setup();
    expect(rows().map((r) => r.classList.contains('active'))).toEqual([true, false, false, false, false]);
  });

  it('click on Terminal emits shell', async () => {
    const { rows, settle, host } = await setup();
    rows()[4].click();
    await settle();
    expect(host.picked).toEqual(['shell']);
  });

  it('ArrowDown then Enter emits claude', async () => {
    const { key, host } = await setup();
    await key('ArrowDown');
    await key('Enter');
    expect(host.picked).toEqual(['claude']);
  });

  it('ArrowUp from the first row wraps to Terminal', async () => {
    const { key, rows, host } = await setup();
    await key('ArrowUp');
    expect(rows()[4].classList).toContain('active');
    await key('Enter');
    expect(host.picked).toEqual(['shell']);
  });
});
