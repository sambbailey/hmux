import { Component, CUSTOM_ELEMENTS_SCHEMA, input, output } from '@angular/core';
import { By } from '@angular/platform-browser';
import { TestBed } from '@angular/core/testing';
import { AgentDto, SubagentDto } from '../api.service';
import { AgentCellComponent } from '../agent-cell.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';

@Component({ selector: 'hmx-agent-cell', template: '<hmx-terminal-pane></hmx-terminal-pane><textarea></textarea><ng-content />', schemas: [CUSTOM_ELEMENTS_SCHEMA] })
class StubCell {
  agent = input.required<AgentDto>();
  active = input(true);
  peek = input(false);
  paneKey = input('');
  fontSize = input(13);
  theme = input('dark');
  elapsed = input<string | null>(null);
  waitingOnBg = input(false);
  leadName = input<string | null>(null);
  hasTeammates = input(false);
  openSub = input<SubagentDto | null>(null);
  closeSub = output<void>();
  messageLead = output<SubagentDto>();
  login = output<void>();
  runAgain = output<void>();
  focused = 0;
  focus = () => void this.focused++;
  finds = 0;
  openFind = () => void this.finds++;
  inSub = true;
  leaveSubagent = () => (this.inSub ? !(this.inSub = false) : false);
}
const sub: SubagentDto = { id: 's1', agentType: 'Explore', label: 'find it', startedMs: 1, running: true };
const agent = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a1', name: 'Fix cart', status: 'idle', kind: 'acp', ...over });

describe('OverviewPanelComponent', () => {
  function render(a: AgentDto, subId: string | null = null, head = false) {
    TestBed.overrideComponent(OverviewPanelComponent, {
      remove: { imports: [AgentCellComponent] },
      add: { imports: [StubCell] },
    });
    const view = TestBed.inject(OverviewViewService);
    view.open();
    view.show(a.id, subId);
    const f = TestBed.createComponent(OverviewPanelComponent);
    f.componentRef.setInput('agent', a);
    f.componentRef.setInput('where', 'store · build-box');
    f.componentRef.setInput('path', '/x/store');
    f.componentRef.setInput('paneKey', 'a1:0');
    f.componentRef.setInput('head', head);
    const did: string[] = [];
    f.componentInstance.jump.subscribe(() => did.push('jump'));
    f.componentInstance.leave.subscribe(() => did.push('leave'));
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const esc = (from: Element = el) => {
      const e = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
      from.dispatchEvent(e);
      f.detectChanges();
      return e;
    };
    const cell = f.debugElement.query(By.directive(StubCell)).componentInstance as StubCell;
    return { f, el, did, view, esc, cell, q: (s: string) => el.querySelector<HTMLElement>(s) };
  }

  it('beside the sidebar the title bar says whose it is', () => {
    const { q } = render(agent());
    expect(q('header')).toBeNull();
  });

  it('alone in a narrow window it says whose it is, with a way back', () => {
    const { el, q, did, view } = render(agent(), null, true);
    expect(q('h2')!.textContent).toContain('Fix cart');
    expect(el.textContent).toContain('store · build-box');
    q('.jump')!.click();
    expect(did).toEqual(['jump']);
    q('.back')!.click();
    expect(view.panel()).toBeNull();
    expect(view.visible()).toBe(true);
  });

  for (const kind of ['acp', 'claude', 'shell'] as const) {
    it(`shows ${kind} in its workspace's own agent view, to type and search in`, () => {
      const { f, q, cell } = render(agent({ kind }));
      expect([cell.agent().id, cell.peek(), cell.active(), cell.paneKey()]).toEqual(['a1', true, false, 'a1:0']);
      f.componentInstance.focus();
      expect(cell.focused).toBe(1);
      expect(f.componentInstance.find(q('textarea'))).toBe(true);
      expect(cell.finds).toBe(1);
      expect(f.componentInstance.find(document.body)).toBe(false);
    });
  }

  it('Esc in a terminal is the program’s', () => {
    const { q, esc, did } = render(agent({ kind: 'claude' }));
    expect(esc(q('hmx-terminal-pane')!).defaultPrevented).toBe(false);
    expect(did).toEqual([]);
  });

  it('shows a terminal tab’s subagent there too, and closes it', () => {
    const { f, cell, view } = render(agent({ kind: 'claude', subagents: [sub] }), 's1');
    expect(cell.openSub()).toEqual(sub);
    cell.closeSub.emit();
    f.detectChanges();
    expect(view.sub()).toBeNull();
    expect(cell.openSub()).toBeNull();
  });

  it('Esc goes back one step at a time', () => {
    const { q, esc, did } = render(agent());
    expect(esc(q('textarea')!).defaultPrevented).toBe(true);
    expect(did).toEqual([]); // the subagent shown in the chat
    esc(q('textarea')!);
    expect(did).toEqual(['leave']);
  });

  it('leaves Esc to what took it, and to an open menu', () => {
    const { f, el, q, esc, did, cell } = render(agent({ kind: 'claude' }));
    cell.inSub = false;
    const taken = (e: Event) => e.preventDefault();
    q('hmx-agent-cell')!.addEventListener('keydown', taken);
    esc(q('hmx-agent-cell')!);
    expect(did).toEqual([]);
    q('hmx-agent-cell')!.removeEventListener('keydown', taken);
    const menu = document.createElement('button');
    menu.setAttribute('aria-haspopup', 'menu');
    menu.setAttribute('aria-expanded', 'true');
    el.appendChild(menu);
    esc(menu);
    expect(did).toEqual([]);
    menu.remove();
    esc(el);
    expect(did).toEqual(['leave']);
    f.destroy();
  });
});
