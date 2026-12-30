import { TestBed } from '@angular/core/testing';
import { Component, input, output, signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentCellComponent } from './agent-cell.component';
import { AgentDto, HmuxApi } from './api.service';
import type { FindState } from './find';
import { HeatService } from './heat.service';
import { OverviewViewService } from './overview/overview-view.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { ChatPaneComponent } from './chat-pane.component';

@Component({ selector: 'hmx-terminal-pane', template: '<i class="term-stub"></i>' })
class StubPane {
  readonly endNote = input(true);
  agentId = input.required<string>();
  fontSize = input(13);
  theme = input('dark');
  active = input(true);
  voice = input(false);
  focus = vi.fn();
  findState = signal<FindState>({ index: 2, total: 4 });
  find = vi.fn();
  findStep = vi.fn();
  findClear = vi.fn();
}

@Component({ selector: 'hmx-chat-pane', template: '<i class="chat-stub"></i>' })
class StubChat {
  peek = input(false);
  focus = vi.fn();
  agent = input.required<{ id: string }>();
  leadName = input<string | null>(null);
  hasTeammates = input(false);
  active = input(true);
  login = output<void>();
}

function render(agent: Record<string, unknown>) {
  TestBed.configureTestingModule({
    providers: [{ provide: HmuxApi, useValue: { onBgTasks: async () => () => {}, setFocusedAgent: async () => {} } }],
  });
  TestBed.overrideComponent(AgentCellComponent, {
    remove: { imports: [TerminalPaneComponent, ChatPaneComponent] },
    add: { imports: [StubPane, StubChat] },
  });
  const f = TestBed.createComponent(AgentCellComponent);
  f.componentRef.setInput('agent', { id: 'a1', name: 'A', status: 'idle', ...agent } as AgentDto);
  f.componentRef.setInput('paneKey', 'a1:0');
  f.detectChanges();
  return f;
}

describe('AgentCellComponent', () => {
  it('the status line says where a ticket’s checks stand, and for how long', () => {
    for (const status of ['done', 'idle']) {
      const f = render({ kind: 'acp', status, checks: { state: 'waiting', holder: 'T-54', sinceMs: Date.now() - 130_000 } });
      const line = (f.nativeElement as HTMLElement).querySelector('.status-line')!;
      expect(line.querySelector('.st')!.textContent).toBe('Waiting to run checks · after T-54');
      expect(line.querySelector('.st-time')!.textContent!.trim()).toBe('· 2:10');
      expect(line.textContent).not.toMatch(/Done|Idle|quiet/);
      TestBed.resetTestingModule();
    }
    const asks = render({ kind: 'acp', status: 'needs_you', checks: { state: 'running', sinceMs: 0 } });
    expect((asks.nativeElement as HTMLElement).querySelector('.st')!.textContent).toBe('Needs you');
  });

  it('in Overview it shows a chat too, and gives it the keyboard', () => {
    const f = render({ kind: 'acp' });
    const chat = f.debugElement.query((d) => d.name === 'hmx-chat-pane').componentInstance as StubChat;
    f.componentInstance.focus();
    expect([chat.peek(), chat.focus.mock.calls.length]).toEqual([false, 0]); // its workspace: the box keeps its own
    f.componentRef.setInput('peek', true);
    f.detectChanges();
    f.componentInstance.focus();
    expect([chat.peek(), chat.focus.mock.calls.length]).toEqual([true, 1]);
  });

  it('lets go of its chat too while Overview shows it', () => {
    const f = render({ kind: 'acp' });
    const chat = () => (f.nativeElement as HTMLElement).querySelector('hmx-chat-pane');
    const view = TestBed.inject(OverviewViewService);
    view.open();
    view.show('a1');
    f.detectChanges();
    expect(chat()).toBeNull();
    view.close();
    f.detectChanges();
    expect(chat()).toBeTruthy();
  });

  it('lets go of its terminal while Overview shows it, and takes it back', () => {
    const f = render({ kind: 'shell' });
    const pane = () => (f.nativeElement as HTMLElement).querySelector('hmx-terminal-pane');
    const view = TestBed.inject(OverviewViewService);
    view.open();
    view.show('other');
    f.detectChanges();
    expect(pane()).toBeTruthy();
    view.show('a1');
    f.detectChanges();
    expect(pane()).toBeNull();
    f.componentRef.setInput('peek', true); // the one in Overview itself
    f.detectChanges();
    expect(pane()).toBeTruthy();
    f.componentRef.setInput('peek', false);
    view.close();
    f.detectChanges();
    expect(pane()).toBeTruthy();
  });

  it('renders a terminal pane for a shell agent', () => {
    const el = render({ kind: 'shell' }).nativeElement as HTMLElement;
    expect(el.querySelector('hmx-terminal-pane')).toBeTruthy();
    expect(el.querySelector('hmx-chat-pane')).toBeNull();
    expect(el.querySelector('.status-line .st')?.textContent).toBe('Terminal');
  });

  it('the status line says a tab waits for the usage limit, and until when', () => {
    const at = new Date(Date.now() + 3_600_000);
    const el = render({ kind: 'acp', status: 'running', limitedUntil: at.getTime() / 1000 }).nativeElement as HTMLElement;
    const hm = `${String(at.getHours()).padStart(2, '0')}:${String(at.getMinutes()).padStart(2, '0')}`;
    expect(el.querySelector('.status-line .st')?.textContent).toBe('Waiting for limit');
    expect(el.querySelector('.status-line .st-time')?.textContent).toBe(`· resets ${hm}`);
  });

  it('the status line says how long a running tab has been quiet, in place of its timer', () => {
    const f = render({ kind: 'claude', status: 'running' });
    TestBed.inject(HeatService).apply({ agentId: 'a1', sub: null, heat: 'quiet', silentMs: 9 * 60_000 });
    f.componentRef.setInput('elapsed', '12:41');
    f.detectChanges();
    const t = (f.nativeElement as HTMLElement).querySelector('.status-line .st-time')!;
    expect(t.textContent).toBe('· quiet 9m');
    expect(t.classList.contains('quiet')).toBe(true);
  });

  it('renders a chat pane for an acp agent', () => {
    const el = render({ kind: 'acp' }).nativeElement as HTMLElement;
    expect(el.querySelector('hmx-chat-pane')).toBeTruthy();
    expect(el.querySelector('hmx-terminal-pane')).toBeNull();
  });

  it('shows the footer only when the agent shows a model', () => {
    expect((render({ kind: 'shell' }).nativeElement as HTMLElement).querySelector('.pane-footer')).toBeNull();
  });

  it('shows the footer for a Claude Code terminal tab', () => {
    expect((render({ kind: 'claude' }).nativeElement as HTMLElement).querySelector('.pane-footer')).toBeTruthy();
  });

  it('emits focusCell on pointerdown', () => {
    const f = render({ kind: 'shell' });
    const spy = vi.fn();
    f.componentInstance.focusCell.subscribe(spy);
    (f.nativeElement as HTMLElement).dispatchEvent(new Event('pointerdown', { bubbles: true }));
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it('allows dictation in a plain terminal, not in Claude Code (it has /voice)', () => {
    const pane = (a: Record<string, unknown>) => render(a).debugElement.query((d) => d.name === 'hmx-terminal-pane').componentInstance as StubPane;
    expect(pane({ kind: 'shell' }).voice()).toBe(true);
    TestBed.resetTestingModule();
    expect(pane({ kind: 'shell', claudeActive: true }).voice()).toBe(false);
    TestBed.resetTestingModule();
    expect(pane({ kind: 'claude' }).voice()).toBe(false);
  });

  it('focus() delegates to the terminal pane', () => {
    const f = render({ kind: 'shell' });
    const pane = f.debugElement.query((d) => d.name === 'hmx-terminal-pane').componentInstance as StubPane;
    f.componentInstance.focus();
    expect(pane.focus).toHaveBeenCalled();
  });

  it('passes active through to a chat pane, so only the focused cell reports focus', () => {
    const f = render({ kind: 'acp' });
    const chat = () => (f.debugElement.query((d) => d.name === 'hmx-chat-pane').componentInstance as StubChat).active();
    const cells: boolean[] = [];
    for (const active of [false, true]) {
      f.componentRef.setInput('active', active);
      f.detectChanges();
      cells.push(chat());
    }
    expect(cells).toEqual([false, true]);
  });

  it('focus() on a chat cell is a harmless no-op', () => {
    const f = render({ kind: 'acp' });
    expect(() => f.componentInstance.focus()).not.toThrow();
  });

  describe('find (⌘F)', () => {
    async function open() {
      const f = render({ kind: 'shell' });
      const el = f.nativeElement as HTMLElement;
      const from = document.body.appendChild(document.createElement('input'));
      document.body.appendChild(el);
      from.focus();
      f.componentInstance.openFind();
      f.detectChanges();
      await f.whenStable();
      const pane = f.debugElement.query((d) => d.name === 'hmx-terminal-pane').componentInstance as StubPane;
      const field = el.querySelector<HTMLInputElement>('hmx-find-bar input')!;
      const type = (q: string) => {
        field.value = q;
        field.dispatchEvent(new Event('input'));
        f.detectChanges();
      };
      const key = (k: string, o: KeyboardEventInit = {}) => {
        field.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o }));
        f.detectChanges();
      };
      const count = () => el.querySelector('.count')!.textContent;
      return { f, el, from, pane, field, type, key, count };
    }
    afterEach(() => document.body.replaceChildren());

    it('takes the place of the status line, with the keyboard', async () => {
      const { el, field, count } = await open();
      expect(el.querySelector('.status-line')).toBeNull();
      expect(document.activeElement).toBe(field);
      expect(count()).toBe('');
    });

    it('searches as you type and says where it is', async () => {
      const { f, pane, type, count } = await open();
      type('timeout');
      expect(pane.find).toHaveBeenCalledWith('timeout');
      expect(count()).toBe('3 of 4');
      pane.findState.set({ index: 0, total: 2, screenOnly: true });
      f.detectChanges();
      expect(count()).toBe('1 of 2 on screen');
      pane.findState.set({ index: -1, total: 0 });
      f.detectChanges();
      expect(count()).toBe('No matches');
    });

    it('Enter and ↑ go older, ⇧Enter and ↓ newer', async () => {
      const { el, pane, key } = await open();
      key('Enter');
      key('Enter', { shiftKey: true });
      el.querySelector<HTMLElement>('.older')!.click();
      el.querySelector<HTMLElement>('.newer')!.click();
      expect(pane.findStep.mock.calls.flat()).toEqual([-1, 1, -1, 1]);
    });

    it('Esc clears, gives the keyboard back and shows the status line again', async () => {
      const { el, from, pane, key } = await open();
      key('Escape');
      expect(pane.findClear).toHaveBeenCalled();
      expect(document.activeElement).toBe(from);
      expect(el.querySelector('hmx-find-bar')).toBeNull();
      expect(el.querySelector('.status-line')).toBeTruthy();
    });

    it('⌘F again selects the text', async () => {
      const { f, field, type } = await open();
      type('timeout');
      f.componentInstance.openFind();
      f.detectChanges();
      await f.whenStable();
      expect([field.selectionStart, field.selectionEnd]).toEqual([0, 7]);
    });

    it('another tab in this cell closes it', async () => {
      const { f, el } = await open();
      f.componentRef.setInput('agent', { id: 'a2', name: 'B', status: 'idle', kind: 'shell' } as AgentDto);
      f.detectChanges();
      expect(el.querySelector('hmx-find-bar')).toBeNull();
    });
  });
});
