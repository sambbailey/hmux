import { Component, CUSTOM_ELEMENTS_SCHEMA, input, output, signal } from '@angular/core';
import { By } from '@angular/platform-browser';
import { TestBed } from '@angular/core/testing';
import { AgentDto, SubagentDto } from '../api.service';
import { AgentCellComponent } from '../agent-cell.component';
import { ChatPaneComponent } from '../chat-pane.component';
import { SubagentPanelComponent } from '../subagent-panel.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';

@Component({ selector: 'hmx-chat-pane', template: '<textarea></textarea>' })
class StubChat {
  agent = input.required<AgentDto>();
  leadName = input<string | null>(null);
  hasTeammates = input(false);
  active = input(true);
  peek = input(false);
  login = output<void>();
  pinned = signal(true);
  leaveSubagent = () => (this.pinned() ? (this.pinned.set(false), true) : false);
}
@Component({ selector: 'hmx-agent-cell', template: '<hmx-terminal-pane></hmx-terminal-pane><ng-content />', schemas: [CUSTOM_ELEMENTS_SCHEMA] })
class StubCell {
  agent = input.required<AgentDto>();
  active = input(true);
  peek = input(false);
  paneKey = input('');
  fontSize = input(13);
  theme = input('dark');
  elapsed = input<string | null>(null);
  waitingOnBg = input(false);
  login = output<void>();
  runAgain = output<void>();
  focused = 0;
  focus = () => void this.focused++;
}
@Component({ selector: 'hmx-subagent-panel', template: '' })
class StubSub {
  agentId = input.required<string>();
  sub = input.required<SubagentDto>();
  closable = input(true);
  messageLead = output<void>();
}

const sub: SubagentDto = { id: 's1', agentType: 'Explore', label: 'find it', startedMs: 1, running: true };
const agent = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a1', name: 'Fix cart', status: 'idle', kind: 'acp', ...over });

describe('OverviewPanelComponent', () => {
  function render(a: AgentDto, subId: string | null = null, head = false) {
    TestBed.overrideComponent(OverviewPanelComponent, {
      remove: { imports: [AgentCellComponent, ChatPaneComponent, SubagentPanelComponent] },
      add: { imports: [StubCell, StubChat, StubSub] },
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
    return { f, el, did, view, esc, q: (s: string) => el.querySelector<HTMLElement>(s) };
  }

  it('beside the sidebar the title bar says whose it is', () => {
    const { q } = render(agent());
    expect(q('header')).toBeNull();
    expect(q('hmx-chat-pane')).toBeTruthy();
  });

  it('alone in a narrow window it says whose it is, with a way back', () => {
    const { el, q, did, view } = render(agent(), null, true);
    expect(q('h2')!.textContent).toContain('Fix cart');
    expect(el.textContent).toContain('store · build-box');
    expect(q('hmx-chat-pane')).toBeTruthy();
    expect(q('hmx-agent-cell')).toBeNull();
    q('.jump')!.click();
    expect(did).toEqual(['jump']);
    q('.back')!.click();
    expect(view.panel()).toBeNull();
    expect(view.visible()).toBe(true);
  });

  it('shows a terminal as its workspace does, to type in', () => {
    const { f, el, q } = render(agent({ kind: 'claude' }));
    const cell = f.debugElement.query(By.directive(StubCell)).componentInstance as StubCell;
    expect(q('hmx-chat-pane')).toBeNull();
    expect([cell.peek(), cell.active(), cell.paneKey()]).toEqual([true, false, 'a1:0']);
    expect(el.textContent).not.toContain('Read-only');
    f.componentInstance.focus();
    expect(cell.focused).toBe(1);
  });

  it('Esc in a terminal is the program’s', () => {
    const { q, esc, did } = render(agent({ kind: 'claude' }));
    expect(esc(q('hmx-terminal-pane')!).defaultPrevented).toBe(false);
    expect(did).toEqual([]);
  });

  it('shows a terminal tab’s subagent, with a way back to its lead', () => {
    const { f, q } = render(agent({ kind: 'claude', subagents: [sub] }), 's1');
    expect(q('hmx-subagent-panel')).toBeTruthy();
    expect(q('hmx-agent-cell')).toBeNull();
    q('.back')!.click();
    f.detectChanges();
    expect(q('hmx-subagent-panel')).toBeNull();
    expect(q('hmx-agent-cell')).toBeTruthy();
    expect(q('.back')).toBeNull();
  });

  it('Esc goes back one step at a time', () => {
    const { q, esc, did } = render(agent());
    expect(esc(q('textarea')!).defaultPrevented).toBe(true);
    expect(did).toEqual([]); // the subagent shown in the chat
    esc(q('textarea')!);
    expect(did).toEqual(['leave']);
  });

  it('leaves Esc to what took it, and to an open menu', () => {
    const { f, el, q, esc, did } = render(agent({ kind: 'claude' }));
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
