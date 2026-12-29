import { By } from '@angular/platform-browser';
import { Component, input, output, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, WorkspaceDto } from '../api.service';
import { OpenQuestion } from '../open-question';
import { OpenQuestionsService } from './open-questions.service';
import { OpenTicket, OpenTicketsService, TicketAt } from './open-tickets.service';
import { OverviewPanelComponent } from './overview-panel.component';
import { OverviewViewService } from './overview-view.service';
import { tabHost } from '../side-tab.testing';
import { OverviewComponent, OverviewHost } from './overview.component';
import { Asked } from './questions';
import { openTicket } from './testing';

const NOW = 100_000_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', statusChangedMs: NOW - 60_000, ...over });
const ws = (id: string, agents: AgentDto[], over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents, groups: [], ...over });

const LIST = [
  ws('hmux', [agent('Tickets', { status: 'running' }), agent('Panes', { status: 'running' }), agent('Old')]),
  ws('store', [agent('Cart', { status: 'done' }), agent('Pay', { status: 'done', statusChangedMs: NOW - 120_000 })], { connectionId: 'r1' }),
  ws('empty', []),
];

/** The chat and the terminal have tests of their own. */
@Component({ selector: 'hmx-overview-panel', template: '{{ agent().name }}', providers: [{ provide: OverviewPanelComponent, useExisting: PanelStub }] })
class PanelStub {
  readonly agent = input.required<AgentDto>();
  readonly where = input('');
  readonly path = input('');
  readonly paneKey = input('');
  readonly fontSize = input(13);
  readonly theme = input('dark');
  readonly elapsed = input<string | null>(null);
  readonly waitingOnBg = input(false);
  readonly host = input<unknown>(null);
  readonly covered = input(false);
  readonly runAgain = output<void>();
  readonly ratioChange = output<unknown>();
  readonly leadName = input<string | null>(null);
  readonly hasTeammates = input(false);
  readonly head = input(false);
  readonly leave = output<void>();
  readonly jump = output<void>();
  readonly login = output<void>();
  readonly messageLead = output<unknown>();
  focused = 0;
  focus(): void {
    this.focused++;
  }
  back(): boolean {
    return false;
  }
}

describe('OverviewComponent', () => {
  const stop = vi.fn();
  const open = signal<Asked[]>([]);
  const tickets = signal<TicketAt[]>([]);
  const up = signal(['local', 'r1']);
  const loaded = signal<ReadonlySet<string>>(new Set(['local']));
  const watch = vi.fn(() => stop);
  const refresh = vi.fn();
  const answer = vi.fn<OpenQuestionsService['answer']>();
  const ticketApprove = vi.fn(async (_w: string, _id: number) => {});

  beforeEach(() => {
    localStorage.clear();
    vi.useFakeTimers();
    open.set([]);
    tickets.set([]);
    up.set(['local', 'r1']);
    loaded.set(new Set(['local']));
    answer.mockReset().mockResolvedValue('answered');
    ticketApprove.mockReset().mockResolvedValue(undefined);
    for (const f of [stop, watch, refresh]) f.mockClear();
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: { ticketApprove } },
        { provide: OpenQuestionsService, useValue: { open, up, loaded, watch, answer } },
        { provide: OpenTicketsService, useValue: { tickets, up, loaded, watch, refresh } },
      ],
    });
    TestBed.overrideComponent(OverviewComponent, { remove: { imports: [OverviewPanelComponent] }, add: { imports: [PanelStub] } });
    TestBed.inject(OverviewViewService).visible.set(true);
  });
  afterEach(() => (resize(1024), vi.useRealTimers()));

  function resize(px: number) {
    Object.defineProperty(window, 'innerWidth', { value: px, configurable: true, writable: true });
    window.dispatchEvent(new Event('resize'));
  }

  function render(list = LIST, over: Partial<OverviewHost> = {}) {
    const f = TestBed.createComponent(OverviewComponent);
    const host: OverviewHost = {
      ...tabHost, elapsed: () => '3:05', reason: () => 'Needs permission: Bash', tabOpen: () => false, machine: (w) => (w.connectionId ? 'build-box' : null),
      sims: () => [], ticketTabs: () => [], paneKey: (a) => a.id, fontSize: () => 13, theme: () => 'dark', waitingOnBg: () => false, leadName: () => null, hasTeammates: () => false, ...over,
    };
    const set = (l: WorkspaceDto[]) => (f.componentRef.setInput('workspaces', l), f.detectChanges());
    f.componentRef.setInput('now', NOW);
    f.componentRef.setInput('host', host);
    set(list);
    const el = f.nativeElement as HTMLElement;
    document.body.appendChild(el);
    TestBed.inject(OverviewViewService);
    const cards = () => [...el.querySelectorAll<HTMLElement>('hmx-need-card')];
    const card = (text: string) => cards().find((c) => c.textContent!.includes(text))!;
    const buttons = (e: HTMLElement) => [...e.querySelectorAll<HTMLButtonElement>('.btns button')];
    const press = (e: HTMLElement, label: string) => (buttons(e).find((b) => b.textContent!.trim() === label)!.click(), f.detectChanges());
    const settle = async (ms = 0) => (f.detectChanges(), await vi.advanceTimersByTimeAsync(ms), f.detectChanges());
    const rows = (name: string) => [...el.querySelectorAll(`[data-ws="${name}"] .tab .name`)].map((x) => x.textContent!.trim());
    const pick = (id: string) => (el.querySelector<HTMLElement>(`[data-agent="${id}"]`)!.click(), f.detectChanges());
    const panel = () => el.querySelector('hmx-overview-panel')?.textContent ?? null;
    const dialog = () => el.querySelector<HTMLElement>('hmx-confirm-dialog');
    const say = (label: string) => ([...dialog()!.querySelectorAll('button')].find((b) => b.textContent!.trim() === label)!.click(), f.detectChanges());
    return { f, el, set, cards, card, buttons, press, settle, rows, pick, panel, dialog, say, view: TestBed.inject(OverviewViewService) };
  }

  const base = { askedMs: NOW - 240_000, workspaceId: 'hmux', workspaceName: 'hmux' };
  const permission = (key: string, agentId: string, over: object = {}): Asked => ({
    connection: 'local',
    q: { ...base, key, agentId, from: agentId, kind: 'permission', title: `Bash ${key}`, options: [{ id: 'yes', label: 'Allow', kind: 'allow_once' }, { id: 'no', label: 'Reject', kind: 'reject_once' }], ...over } as OpenQuestion,
  });
  const inStore = (key: string, agentId: string): Asked => ({ ...permission(key, agentId, { workspaceId: 'store' }), connection: 'r1' });
  const at = (over: Partial<OpenTicket> & { id: number }, connection = 'local'): TicketAt => ({ connection, t: openTicket({ workspaceId: 'hmux', sinceMs: NOW - 60_000, ...over }) });
  const waiting = (over: object = {}) => at({ id: 95, agentId: 'Tickets', state: 'review', waitsForOwner: true, baseBranch: 'master', ...over });
  const merged = (over: object = {}) => at({ id: 94, title: 'Log it', state: 'done', sinceMs: NOW - 60_000, ...over });

  it('follows questions and tickets only while it is on screen', () => {
    const { f } = render();
    expect(watch).toHaveBeenCalledTimes(2);
    expect(stop).not.toHaveBeenCalled();
    f.destroy();
    expect(stop).toHaveBeenCalledTimes(2);
  });

  describe('answers', () => {
    it('two agents asking each get their own', async () => {
      open.set([permission('k1', 'Panes'), inStore('k2', 'Cart')]);
      const { card, press, settle } = render();
      press(card('Bash k2'), 'Reject');
      await settle(400);
      press(card('Bash k1'), 'Allow');
      expect(answer.mock.calls).toEqual([['r1', 'k2', { type: 'option', optionId: 'no' }], ['local', 'k1', { type: 'option', optionId: 'yes' }]]);
    });

    it('one click, one answer', async () => {
      let land: (r: 'answered') => void = () => {};
      answer.mockImplementation(() => new Promise((r) => (land = r)));
      open.set([permission('k1', 'Panes'), permission('k2', 'Panes')]);
      const { cards, buttons, press, settle } = render();
      press(cards()[0], 'Allow');
      expect(buttons(cards()[0]).every((b) => b.disabled)).toBe(true);
      press(cards()[0], 'Allow');
      // The next question takes its place: a double click must not answer that one.
      open.set([permission('k2', 'Panes')]);
      land('answered');
      await settle();
      press(cards()[0], 'Allow');
      expect(answer).toHaveBeenCalledTimes(1);
      await settle(500);
      press(cards()[0], 'Allow');
      expect(answer).toHaveBeenLastCalledWith('local', 'k2', { type: 'option', optionId: 'yes' });
    });

    it('a card that moves up because another was answered elsewhere waits a moment', async () => {
      open.set([permission('k1', 'Panes'), inStore('k2', 'Cart')]);
      const { cards, press, settle } = render();
      open.set([inStore('k2', 'Cart')]);
      await settle();
      press(cards()[0], 'Allow');
      expect(answer).not.toHaveBeenCalled();
      await settle(400);
      press(cards()[0], 'Allow');
      expect(answer).toHaveBeenCalledTimes(1);
    });

    it('a card that comes in waits a moment before it takes an answer', async () => {
      const { cards, buttons, settle } = render();
      open.set([permission('k1', 'Panes')]);
      await settle();
      expect(buttons(cards()[0]).every((b) => b.disabled)).toBe(true);
      await settle(400);
      expect(buttons(cards()[0]).some((b) => b.disabled)).toBe(false);
    });

    it('so does the card that moves up when an already answered one goes', async () => {
      answer.mockResolvedValue('gone');
      open.set([permission('k1', 'Panes'), permission('k2', 'Panes')]);
      const { cards, buttons, press, settle } = render();
      press(cards()[0], 'Allow');
      open.set([permission('k2', 'Panes')]);
      await settle(3990);
      expect(cards().length).toBe(2);
      expect(buttons(cards()[1]).some((b) => b.disabled)).toBe(false);
      await settle(20);
      expect(cards().length).toBe(1);
      expect(buttons(cards()[0]).every((b) => b.disabled)).toBe(true);
    });

    it('says when it was already answered, for 4 s', async () => {
      answer.mockImplementation(async () => (open.set([]), 'gone'));
      open.set([permission('k1', 'Panes')]);
      const { el, card, press, settle } = render();
      press(card('Bash k1'), 'Allow');
      await settle();
      expect(card('Bash k1').textContent).toContain('Already answered');
      await settle(4_000);
      expect(el.querySelector('hmx-need-card')).toBeNull();
    });

    it('a failure says why, and the buttons come back', async () => {
      answer.mockRejectedValue('the board is not ready');
      open.set([permission('k1', 'Panes')]);
      const { card, buttons, press, settle } = render();
      press(card('Bash k1'), 'Allow');
      await settle(400);
      expect(card('Bash k1').querySelector('[role=status]')!.textContent).toBe('the board is not ready');
      expect(buttons(card('Bash k1')).some((b) => b.disabled)).toBe(false);
    });

    it('the keyboard goes on to the next card, else to the agent', async () => {
      answer.mockImplementation(async (_c, key) => (open.update((l) => l.filter((a) => a.q.key !== key)), 'answered'));
      open.set([permission('k1', 'Panes'), inStore('k2', 'Cart')]);
      const { cards, buttons, settle } = render();
      buttons(cards()[0])[0].focus();
      buttons(cards()[0])[0].click();
      await settle(500);
      expect((document.activeElement as HTMLElement).dataset['card']).toBe('r1:k2');
      buttons(cards()[0])[0].focus();
      buttons(cards()[0])[0].click();
      await settle(500);
      expect((document.activeElement as HTMLElement).dataset['agent']).toBe('Cart');
    });
  });

  describe('approving a merge', () => {
    it('asks first; Cancel sends nothing', async () => {
      tickets.set([waiting()]);
      const { card, press, dialog, say, settle } = render();
      press(card('T-95'), 'Approve');
      expect(dialog()!.querySelector('h2')!.textContent).toBe('Merge T-95 into master?');
      say('Cancel');
      await settle();
      expect(dialog()).toBeNull();
      expect(ticketApprove).not.toHaveBeenCalled();
    });

    it('one confirm merges once', async () => {
      tickets.set([waiting({ baseBranch: null })]);
      const { card, press, buttons, dialog, say, settle } = render();
      press(card('T-95'), 'Approve');
      expect(dialog()!.querySelector('h2')!.textContent).toBe('Merge T-95?');
      say('Merge');
      expect(buttons(card('T-95')).every((b) => b.disabled)).toBe(true);
      await settle(400);
      expect(ticketApprove.mock.calls).toEqual([['hmux', 95]]);
      expect(refresh).toHaveBeenCalled();
    });

    it('Merge counts also right after another card went', async () => {
      tickets.set([waiting()]);
      open.set([permission('k1', 'Panes')]);
      const { card, press, settle, say } = render();
      press(card('T-95'), 'Approve');
      open.set([]);
      await settle();
      say('Merge');
      await settle();
      expect(ticketApprove).toHaveBeenCalledWith('hmux', 95);
    });

    it('lies over the title bar too, and ⌘F stays out of it', async () => {
      tickets.set([waiting()]);
      const { f, el, card, press, settle, say } = render();
      expect(el.classList.contains('asking')).toBe(false);
      press(card('T-95'), 'Approve');
      expect(el.classList.contains('asking')).toBe(true);
      f.componentInstance.find();
      await settle(10);
      expect(document.activeElement?.closest('.find')).toBeFalsy();
      say('Cancel');
      expect(el.classList.contains('asking')).toBe(false);
    });

    it('a ticket that moved on meanwhile is not merged, and says so', async () => {
      tickets.set([waiting()]);
      const { card, press, dialog, settle } = render();
      press(card('T-95'), 'Approve');
      tickets.set([waiting({ sinceMs: NOW, waitsForOwner: false })]);
      await settle();
      expect(dialog()).toBeNull();
      expect(card('T-95').textContent).toContain('T-95 has moved on');
      expect(ticketApprove).not.toHaveBeenCalled();
      await settle(4_000);
      expect(card('T-95')).toBeUndefined();
    });

    it('back in review after changes it has to be asked again', async () => {
      tickets.set([waiting()]);
      const { card, press, dialog, settle } = render();
      press(card('T-95'), 'Approve');
      tickets.set([waiting({ sinceMs: NOW })]);
      await settle();
      expect(dialog()).toBeNull();
      expect(ticketApprove).not.toHaveBeenCalled();
    });

    it('a failure says why, and Approve comes back', async () => {
      ticketApprove.mockRejectedValue('checkout is dirty');
      tickets.set([waiting()]);
      const { card, press, buttons, say, settle } = render();
      press(card('T-95'), 'Approve');
      say('Merge');
      await settle(400);
      expect(card('T-95').textContent).toContain('checkout is dirty');
      expect(buttons(card('T-95')).some((b) => b.disabled)).toBe(false);
    });

    it('its machine goes away: the question goes with it', async () => {
      tickets.set([at({ id: 7, workspaceId: 'store', state: 'review', waitsForOwner: true }, 'r1')]);
      const { el, card, press, dialog, settle } = render();
      press(card('T-7'), 'Approve');
      up.set(['local']);
      tickets.set([]);
      await settle();
      expect(dialog()).toBeNull();
      expect(el.querySelector('hmx-need-card')).toBeNull();
    });
  });

  describe('the agent beside it', () => {
    it('opens on the agent the workspace was on, unfolded, with the keyboard in it', async () => {
      const view = TestBed.inject(OverviewViewService);
      view.setFold('hmux', true);
      view.visible.set(false);
      view.open('Panes');
      const { f, el, settle } = render();
      await settle(1);
      expect(view.panel()).toBe('Panes');
      expect(el.querySelector('hmx-side-tab.selected .name')!.textContent).toBe('Panes');
      expect((f.debugElement.query(By.directive(PanelStub)).componentInstance as PanelStub).focused).toBe(1);
    });

    it('opens on whoever has waited longest', () => {
      open.set([inStore('k2', 'Cart')]);
      expect(render().panel()).toBe('Cart');
    });

    it('a card without an agent, and no other: not an empty half', () => {
      tickets.set([waiting({ agentId: undefined })]);
      const { el, cards, panel } = render([ws('hmux', [])]);
      expect(cards().length).toBe(1);
      expect(panel()).toBeNull();
      expect(el.querySelector('hmx-overview-empty')).toBeTruthy();
    });

    it('collapsed, a card without an agent opens its ticket', () => {
      tickets.set([waiting({ agentId: undefined })]);
      const { f, el, view } = render();
      view.toggleRail();
      f.detectChanges();
      const to: unknown[] = [];
      f.componentInstance.openTicket.subscribe((t) => to.push(t));
      el.querySelector<HTMLElement>('hmx-overview-rail [data-card]')!.click();
      expect(to).toEqual([{ workspaceId: 'hmux', ticketId: 95 }]);
    });

    it('else on the last one looked at, else on the first row', () => {
      expect(render().panel()).toBe('Tickets');
      localStorage.setItem('hmux.overview.last', '"Old"');
      TestBed.inject(OverviewViewService).panel.set(null);
      expect(render().panel()).toBe('Old');
      localStorage.setItem('hmux.overview.last', '"removed"');
      TestBed.inject(OverviewViewService).panel.set(null);
      expect(render().panel()).toBe('Tickets');
    });

    it('waits a moment for what machines have to say', async () => {
      loaded.set(new Set());
      const { panel, settle } = render();
      expect(panel()).toBeNull();
      open.set([permission('k1', 'Panes')]);
      loaded.set(new Set(['local']));
      await settle();
      expect(panel()).toBe('Panes');
    });

    it('but not for ever', async () => {
      loaded.set(new Set());
      const { panel, settle } = render();
      await settle(600);
      expect(panel()).toBe('Tickets');
    });

    it('looked at, a finished one stays where it was', () => {
      const { set, rows, pick } = render();
      pick('Pay');
      set(LIST.map((w) => ({ ...w, agents: w.agents.map((a) => (a.id === 'Pay' ? { ...a, status: 'idle' as const, statusChangedMs: NOW } : a)) })));
      expect(rows('store')).toEqual(['Cart', 'Pay']);
    });

    it('removed, the next one in its workspace is picked', () => {
      const { set, pick, panel } = render();
      pick('Panes');
      set(LIST.map((w) => ({ ...w, agents: w.agents.filter((a) => a.id !== 'Panes') })));
      expect(panel()).toBe('Old');
    });

    it('in a narrow window nothing opens by itself, and an opened one covers the list', () => {
      resize(800);
      const { f, el, pick, panel, view } = render();
      expect(panel()).toBeNull();
      const side = el.querySelector<HTMLElement>('hmx-overview-sidebar')!;
      expect(side.style.display).toBe('');
      pick('Panes');
      expect(panel()).toBe('Panes');
      expect(side.style.display).toBe('none');
      expect(f.componentInstance.back()).toBe(true);
      f.detectChanges();
      expect(view.panel()).toBeNull();
      expect(side.style.display).toBe('');
    });

    it('wide, Esc has nothing to go back to', () => {
      expect(render().f.componentInstance.back()).toBe(false);
    });

    it('tells the title bar whose it is', () => {
      tickets.set([at({ id: 98, title: 'Keep sizes', agentId: 'Panes', branch: 'split-sizes' })]);
      const { f, pick } = render();
      pick('Panes');
      const t = f.componentInstance.title()!;
      expect([t.ws.name, t.branch, t.agent?.id, t.name, t.ticket?.t.label]).toEqual(['hmux', 'split-sizes', 'Panes', 'Keep sizes', 'T-98']);
      pick('Cart');
      const c = f.componentInstance.title()!;
      expect([c.ws.name, c.branch, c.name, c.ticket]).toEqual(['store', null, 'Cart', null]);
    });
  });

  it('a click on an agent, open already or not, puts the keyboard in its chat', async () => {
    const { f, pick, settle } = render();
    await settle();
    const stub = () => f.debugElement.query(By.directive(PanelStub)).componentInstance as PanelStub;
    const before = stub().focused;
    pick('Panes');
    await settle();
    expect(stub().focused).toBe(before + 1);
    pick('Panes');
    await settle();
    expect(stub().focused).toBe(before + 2);
  });

  describe('closing and ⌘ numbers', () => {
    const many = () => [ws('hmux', [agent('A'), agent('B'), agent('C'), agent('sh', { kind: 'shell' })]), ws('store', [agent('Cart'), agent('Pay')]), ws('empty', [])];

    it('a closed one gives way to the next in its workspace, the last one to the one before', () => {
      const { set, pick, panel } = render(many());
      const without = (...ids: string[]) => many().map((w) => ({ ...w, agents: w.agents.filter((a) => !ids.includes(a.id)) }));
      pick('Cart');
      set(without('Cart'));
      expect(panel()).toBe('Pay');
      pick('B');
      set(without('Cart', 'B'));
      expect(panel()).toBe('C');
      pick('sh');
      set(without('Cart', 'B', 'sh'));
      expect(panel()).toBe('C');
    });

    it('⌘W closes the open one', () => {
      const { f, pick } = render(many());
      const closed: string[] = [];
      f.componentInstance.closeTab.subscribe((r) => closed.push(r.key));
      pick('Cart');
      f.componentInstance.closeOpen();
      expect(closed).toEqual([expect.stringContaining('Cart')]);
    });

    it('⌘N counts the tabs of the open one’s workspace, and unfolds it', () => {
      const { f, pick, panel, rows, view } = render(many());
      pick('Cart');
      view.setFold('store', true);
      f.componentInstance.pickTab(1);
      f.detectChanges();
      expect(panel()).toBe('Pay');
      expect(rows('store')).toEqual(['Cart', 'Pay']);
      f.componentInstance.pickTab(7);
      f.detectChanges();
      expect(panel()).toBe('Pay');
    });

    it('⌥⌘N goes to that workspace’s last looked at, else its first; an empty one is opened', () => {
      const { f, pick, panel } = render(many());
      const opened: string[] = [];
      f.componentInstance.openWorkspace.subscribe((id) => opened.push(id));
      const go = (n: number) => (f.componentInstance.pickGroup(n), f.detectChanges());
      pick('B');
      go(1);
      expect(panel()).toBe('Cart');
      go(0);
      expect(panel()).toBe('B');
      go(2);
      expect(opened).toEqual(['empty']);
    });
  });

  it('no agent anywhere: offers a new one', () => {
    expect(render([ws('hmux', [])]).el.querySelector('hmx-overview-empty h2')!.textContent).toBe('No agents yet');
  });

  it('only idle ones: one of them is open', () => {
    expect(render([ws('hmux', [agent('Old')])]).panel()).toBe('Old');
  });

  it('a ticket’s or a simulator’s tab opens in its workspace', () => {
    const { f, el } = render(LIST, { ticketTabs: (w) => (w.id === 'hmux' ? [{ id: 5, name: 'Mine' }] : []) });
    const out: unknown[] = [];
    f.componentInstance.openTab.subscribe((r) => out.push([r.ws.id, r.ticketTab]));
    [...el.querySelectorAll<HTMLElement>('.tab')].find((r) => r.textContent!.includes('T-5Mine'))!.click();
    expect(out).toEqual([['hmux', 5]]);
  });

  it('collapsed, the rail stands in for the sidebar', () => {
    const { f, el, view } = render();
    view.toggleRail();
    f.detectChanges();
    expect(el.querySelector('hmx-overview-sidebar')).toBeNull();
    el.querySelector<HTMLElement>('hmx-overview-rail [data-agent="Panes"]')!.click();
    f.detectChanges();
    expect(view.panel()).toBe('Panes');
  });

  it('the card of the open agent is filled, and only that one', () => {
    open.set([inStore('k2', 'Cart'), inStore('k3', 'Pay')]);
    const { f, el, view } = render();
    const on = () => [...el.querySelectorAll('hmx-need-card')].map((c) => [c.classList.contains('on'), c.querySelector('.pick')!.getAttribute('aria-pressed')]);
    const card = el.querySelector<HTMLElement>('hmx-need-card .pick[data-agent]')!;
    card.click();
    f.detectChanges();
    expect(view.panel()).toBe(card.getAttribute('data-agent'));
    expect(on().filter(([o]) => o)).toEqual([[true, 'true']]);
    expect(card.closest('hmx-need-card')!.classList.contains('on')).toBe(true);
  });
});
