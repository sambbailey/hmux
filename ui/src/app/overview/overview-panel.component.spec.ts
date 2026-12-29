import { Component, input, output, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { AgentDto, SubagentDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { SubagentPanelComponent } from '../subagent-panel.component';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';
import { ServerCalls } from './server-calls.service';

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
  function render(a: AgentDto, subId: string | null = null) {
    TestBed.configureTestingModule({ providers: [{ provide: ServerCalls, useValue: { terminalText: async () => '$ ls' } }] });
    TestBed.overrideComponent(OverviewPanelComponent, {
      remove: { imports: [ChatPaneComponent, SubagentPanelComponent] },
      add: { imports: [StubChat, StubSub] },
    });
    const view = TestBed.inject(OverviewViewService);
    view.open();
    view.show(a.id, subId);
    const f = TestBed.createComponent(OverviewPanelComponent);
    f.componentRef.setInput('agent', a);
    f.componentRef.setInput('where', 'store · build-box');
    f.componentRef.setInput('machine', 'build-box');
    const did: string[] = [];
    f.componentInstance.jump.subscribe(() => did.push('jump'));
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

  it('shows a chat, only looking, with where it runs', () => {
    const { el, q, did, view } = render(agent());
    expect(q('h2')!.textContent).toContain('Fix cart');
    expect(el.textContent).toContain('store · build-box');
    expect(q('hmx-chat-pane')).toBeTruthy();
    expect(q('hmx-terminal-text')).toBeNull();
    q('.jump')!.click();
    expect(did).toEqual(['jump']);
    q('.x')!.click();
    expect(view.panel()).toBeNull();
    expect(view.visible()).toBe(true);
  });

  it('shows a terminal as text, and says it cannot be typed in here', () => {
    const { el, q } = render(agent({ kind: 'claude' }));
    expect(q('hmx-terminal-text')).toBeTruthy();
    expect(q('hmx-chat-pane')).toBeNull();
    expect(el.textContent).toContain('Read-only here. Open the workspace to type in it.');
  });

  it('shows a terminal tab’s subagent, with a way back to its lead', () => {
    const { f, q } = render(agent({ kind: 'claude', subagents: [sub] }), 's1');
    expect(q('hmx-subagent-panel')).toBeTruthy();
    expect(q('hmx-terminal-text')).toBeNull();
    q('.back')!.click();
    f.detectChanges();
    expect(q('hmx-subagent-panel')).toBeNull();
    expect(q('hmx-terminal-text')).toBeTruthy();
    expect(q('.back')).toBeNull();
  });

  it('Esc goes back one step at a time', () => {
    const { q, esc, view } = render(agent());
    expect(esc(q('textarea')!).defaultPrevented).toBe(true);
    expect(view.panel()).toBe('a1'); // the subagent shown in the chat
    esc(q('textarea')!);
    expect(view.panel()).toBeNull();
    expect(view.visible()).toBe(true);
  });

  it('leaves Esc to what took it, and to an open menu', () => {
    const { f, el, q, esc, view } = render(agent({ kind: 'claude' }));
    const taken = (e: Event) => e.preventDefault();
    q('hmx-terminal-text')!.addEventListener('keydown', taken);
    esc(q('hmx-terminal-text')!);
    expect(view.panel()).toBe('a1');
    q('hmx-terminal-text')!.removeEventListener('keydown', taken);
    const menu = document.createElement('button');
    menu.setAttribute('aria-haspopup', 'menu');
    menu.setAttribute('aria-expanded', 'true');
    el.appendChild(menu);
    esc(menu);
    expect(view.panel()).toBe('a1');
    menu.remove();
    esc(el);
    expect(view.panel()).toBeNull();
    f.destroy();
  });
});
