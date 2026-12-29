import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, WorkspaceDto } from '../api.service';
import type { Burner } from '../burners';
import { BurnerPopup } from '../burner-popup';
import { OpenQuestion } from '../open-question';
import { OpenQuestionsService } from './open-questions.service';
import { OverviewViewService } from './overview-view.service';
import { OverviewComponent, OverviewHost } from './overview.component';
import { Asked } from './wall-questions';
import { ServerCalls } from './server-calls.service';

const NOW = 10_000_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', statusChangedMs: NOW - 60_000, ...over });
const ws = (id: string, agents: AgentDto[], over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents, groups: [], ...over });

const LIST = [
  ws('hmux', [agent('Tickets', { status: 'needs_you' }), agent('Panes', { status: 'running' })]),
  ws('store', [agent('Cart', { status: 'done' })], { connectionId: 'r1' }),
  ws('empty', []),
];

describe('OverviewComponent', () => {
  const stop = vi.fn();
  const watchActions = vi.fn(() => stop);
  const open = signal<Asked[]>([]);
  const heard = signal<ReadonlySet<string>>(new Set(['local']));
  const watch = vi.fn(() => () => {});
  const answer = vi.fn<OpenQuestionsService['answer']>();
  beforeEach(() => {
    open.set([]);
    heard.set(new Set(['local']));
    answer.mockReset().mockResolvedValue('answered');
    stop.mockClear();
    watchActions.mockClear();
    TestBed.configureTestingModule({
      providers: [
        { provide: OpenQuestionsService, useValue: { open, heard, watch, answer } },
        { provide: ServerCalls, useValue: { lastActions: signal(new Map([['Panes', 'Edit pane.rs']])), watchActions } },
      ],
    });
  });

  function render(list = LIST, over: Partial<OverviewHost> = {}) {
    const f = TestBed.createComponent(OverviewComponent);
    const host: OverviewHost = {
      elapsed: () => '3:05', reason: () => 'Needs permission: Bash', tabOpen: () => false, burners: () => [], finished: () => 0,
      machine: (w) => (w.connectionId ? 'build-box' : null), leadName: () => null, hasTeammates: () => false, ...over,
    };
    f.componentRef.setInput('workspaces', list);
    f.componentRef.setInput('now', NOW);
    f.componentRef.setInput('host', host);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const box = (name: string) => el.querySelector<HTMLElement>(`section[aria-label="${name}"]`)!;
    const rows = (name: string) => [...box(name).querySelectorAll('.nm')].map((x) => x.textContent!.trim());
    const show = (label: string) => {
      [...el.querySelectorAll<HTMLElement>('.hmx-seg button')].find((b) => b.textContent!.includes(label))!.click();
      f.detectChanges();
    };
    return { f, el, box, rows, show };
  }

  it('draws a box per workspace, with its machine when it is not this Mac', () => {
    const { el, box, rows } = render();
    expect(el.querySelectorAll('section').length).toBe(3);
    expect(rows('hmux')).toEqual(['Tickets', 'Panes']);
    expect(box('store').querySelector('.mach')!.textContent).toBe('build-box');
    expect(box('hmux').querySelector('.mach')).toBeNull();
    expect(box('hmux').textContent).toContain('Edit pane.rs');
    expect(box('hmux').textContent).toContain('Needs permission: Bash');
  });

  it("a remote box offers every agent, this Mac's only the added ones", () => {
    const { f, box } = render();
    f.componentRef.setInput('agents', ['codex']);
    const kinds = (name: string) => {
      const button = box(name).querySelector<HTMLElement>('hmx-new-agent-menu .new')!;
      button.click();
      f.detectChanges();
      const labels = [...document.querySelectorAll('hmx-agent-kind-list .label')].map((x) => x.textContent);
      button.click();
      f.detectChanges();
      return labels;
    };
    expect(kinds('hmux')).not.toContain('Grok Build');
    expect(kinds('store')).toContain('Grok Build');
  });

  describe('the panel’s width', () => {
    const was = window.innerWidth;
    const size = (w: number) => ((window.innerWidth = w), window.dispatchEvent(new Event('resize')));
    beforeEach(() => localStorage.clear());
    afterEach(() => size(was));
    function opened(w: number) {
      size(w);
      const r = render(LIST.map((x) => ({ ...x, agents: x.agents.map((a) => ({ ...a, kind: 'shell' as const })) })));
      const cols = () => r.el.querySelectorAll('.col').length;
      const before = cols();
      TestBed.inject(OverviewViewService).show('Tickets');
      r.f.detectChanges();
      const split = () => r.el.querySelector<HTMLElement>('[role=separator]');
      const width = () => r.el.querySelector<HTMLElement>('hmx-overview-panel')!.style.flexBasis;
      const drag = (from: number, to: number) => {
        split()!.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, cancelable: true, clientX: from }));
        window.dispatchEvent(new MouseEvent('pointermove', { clientX: to }));
        window.dispatchEvent(new MouseEvent('pointerup', { clientX: to }));
        r.f.detectChanges();
      };
      const key = (k: string) => (split()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true })), r.f.detectChanges());
      return { ...r, cols, before, split, width, drag, key };
    }

    it('is 40% of the window, and the wall has the columns that fit beside it', () => {
      const { before, cols, width } = opened(1700);
      expect([before, cols()]).toEqual([3, 2]);
      expect(width()).toBe('680px');
      size(1000);
      TestBed.tick();
      expect(width()).toBe('440px');
      expect(cols()).toBe(1);
    });

    it('follows a drag, within what leaves both sides usable, and is remembered as a share', () => {
      const a = opened(1700);
      a.drag(1020, 870);
      expect(a.width()).toBe('830px');
      window.dispatchEvent(new MouseEvent('pointermove', { clientX: 400 }));
      a.f.detectChanges();
      expect(a.width()).toBe('830px');
      a.drag(870, 0);
      expect(a.width()).toBe('1280px');
      a.drag(320, 1690);
      expect(a.width()).toBe('360px');
      a.drag(1340, 850);
      expect(a.width()).toBe('850px');
      a.f.destroy();
      const b = opened(1400);
      expect(b.width()).toBe('700px');
    });

    it('moves with the arrow keys and a double click puts it back', () => {
      const { split, width, key } = opened(1700);
      key('ArrowLeft');
      expect(width()).toBe('696px');
      expect(split()!.getAttribute('aria-valuenow')).toBe('696');
      key('ArrowRight');
      key('ArrowRight');
      expect(width()).toBe('664px');
      split()!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      TestBed.tick();
      expect(width()).toBe('680px');
      expect(localStorage.length).toBe(0);
    });

    it('has no handle where the panel covers the wall', () => {
      expect(opened(899).split()).toBeNull();
    });
  });

  it('a filter leaves the boxes where they are', () => {
    const { el, box, rows, show } = render();
    const order = () => [...el.querySelectorAll('.col')].map((c) => [...c.querySelectorAll('section')].map((s) => s.getAttribute('aria-label')));
    const before = order();
    show('Need you');
    expect(order()).toEqual(before);
    expect(rows('hmux')).toEqual(['Tickets']);
    expect(box('store').textContent).toContain('None here');
    expect(box('empty').textContent).toContain('None here');
    show('All');
    expect(box('empty').textContent).not.toContain('None here');
  });

  it('shows how many each filter has', () => {
    const { el } = render();
    const seg = [...el.querySelectorAll('.hmx-seg button')].map((b) => b.textContent!.replace(/\s+/g, ' ').trim());
    expect(seg).toEqual(['All 3', 'Need you 1', 'Quiet 0', 'Working 1', 'Done 1']);
  });

  it('opens a workspace, an agent, and a new tab in the right place', () => {
    const { f, el, box } = render();
    const opened: string[] = [];
    f.componentInstance.openWorkspace.subscribe((id) => opened.push(`ws ${id}`));
    f.componentInstance.openAgent.subscribe((id) => opened.push(`agent ${id}`));
    f.componentInstance.create.subscribe((e) => opened.push(`${e.kind} in ${e.workspaceId}`));
    box('store').querySelector<HTMLElement>('.ws')!.click();
    vi.spyOn(TestBed.inject(OverviewViewService), 'show').mockImplementation(() => {});
    const pick = box('hmux').querySelector<HTMLElement>('.row .pick')!;
    for (const detail of [1, 2]) pick.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }));
    box('store').querySelector<HTMLElement>('hmx-new-agent-menu .new')!.click();
    f.detectChanges();
    [...el.querySelectorAll<HTMLElement>('hmx-agent-kind-list button, hmx-agent-kind-list [role=menuitem]')].find((b) => b.textContent!.includes('Terminal'))!.click();
    expect(opened).toEqual(['ws store', 'agent Tickets', 'shell in store']);
  });

  it('offers the added agents, and to add one', () => {
    const { f, el, box } = render();
    f.componentRef.setInput('agents', ['codex']);
    f.detectChanges();
    let adds = 0;
    f.componentInstance.addAgent.subscribe(() => adds++);
    box('hmux').querySelector<HTMLElement>('hmx-new-agent-menu .new')!.click();
    f.detectChanges();
    const rows = [...el.querySelectorAll<HTMLElement>('hmx-agent-kind-list .row')];
    expect(rows.map((r) => r.querySelector('.label')!.textContent)).toEqual(['Codex', 'Terminal', 'Add agent…']);
    rows[2].click();
    expect(adds).toBe(1);
  });

  it('a double click opens the row it began on, though the wall has moved under it', () => {
    const { f, el, box } = render(LIST.map((w) => ({ ...w, agents: w.agents.map((a) => ({ ...a, kind: 'shell' as const })) })));
    const view = TestBed.inject(OverviewViewService);
    vi.spyOn(view, 'show').mockImplementation(() => {});
    const opened: string[] = [];
    f.componentInstance.openAgent.subscribe((id) => opened.push(id));
    const click = (on: Element, detail: number, x = 300) => on.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail, clientX: x, clientY: 90 }));
    const pick = (id: string) => el.querySelector(`[data-agent="${id}"]`)!;
    click(pick('Tickets'), 1);
    click(pick('Cart'), 2);
    expect(opened).toEqual(['Tickets']);
    expect(view.show).toHaveBeenCalledTimes(1);
    // Two rows, one after the other, are two clicks.
    click(pick('Panes'), 1);
    click(pick('Cart'), 1, 700);
    expect(opened).toEqual(['Tickets']);
    expect(view.show).toHaveBeenCalledTimes(3);
    // A double click elsewhere is not a row's.
    click(box('hmux').querySelector('.ws')!, 1);
    click(box('hmux').querySelector('.ws')!, 2);
    expect(opened).toEqual(['Tickets']);
  });

  it('a lead’s dots open the list of its subagents, finished ones too', () => {
    const b: Burner[] = [{ id: 's', name: 'tests', state: 'active' }];
    const { box } = render(LIST, { burners: (a) => (a.id === 'Panes' ? b : []), finished: (a) => (a.id === 'Cart' ? 2 : 0) });
    expect(box('hmux').querySelectorAll('hmx-burner-row button').length).toBe(1);
    expect(box('store').querySelector('hmx-burner-row')!.textContent).toContain('2');
    box('hmux').querySelector<HTMLElement>('hmx-burner-row button')!.click();
    expect(TestBed.inject(BurnerPopup).shown()?.leadId).toBe('Panes');
    TestBed.inject(BurnerPopup).hide();
  });

  it('an 80-character name does not widen the box', () => {
    const name = 'n'.repeat(80);
    const { f, box } = render([ws('w', [agent(name)], { name: 'w'.repeat(40) })]);
    document.body.appendChild(f.nativeElement);
    const nm = box('w'.repeat(40)).querySelector('.nm')!;
    expect(getComputedStyle(nm).textOverflow).toBe('ellipsis');
    expect(getComputedStyle(nm).overflow).toBe('hidden');
    expect(getComputedStyle(box('w'.repeat(40)).parentElement!).minWidth).toMatch(/^0(px)?$/);
  });

  it('asks what agents did last only while it is on screen', () => {
    const { f } = render();
    expect(watchActions).toHaveBeenCalledOnce();
    expect(stop).not.toHaveBeenCalled();
    f.destroy();
    expect(stop).toHaveBeenCalledOnce();
  });

  describe('questions', () => {
    const base = { askedMs: NOW - 240_000, workspaceId: 'hmux', workspaceName: 'hmux' };
    const permission = (key: string, agentId: string, over: object = {}): Asked => ({
      connection: 'local',
      q: { ...base, key, agentId, from: agentId, kind: 'permission', title: `Bash ${key}`, options: [{ id: 'yes', label: 'Allow', kind: 'allow_once' }, { id: 'no', label: 'Reject', kind: 'reject_once' }], ...over } as OpenQuestion,
    });
    const choice = (key: string, agentId: string, fields = 1): Asked => ({
      connection: 'local',
      q: {
        ...base, key, agentId, from: agentId, kind: 'question', message: 'Which one?',
        fields: [...Array.from({ length: fields }, (_, i) => ({ key: `q${i}`, title: 'Which', kind: 'single' as const, options: [{ value: 'a', title: 'First' }] })), { key: 'o', title: 'Other', kind: 'text' }],
      },
    });
    const ticket = (over: object = {}): Asked => ({
      connection: 'local',
      q: { ...base, key: 't1', agentId: 'Tickets', from: 'T-87', kind: 'ticket', ticketId: 87, ticketTitle: 'Find bar', question: 'Ship it?', detail: null, file: null, approval: true, planChange: false, ...over } as OpenQuestion,
    });
    const setup = (list = LIST) => {
      const r = render(list);
      const row = (id: string) => r.el.querySelector<HTMLElement>(`[data-agent="${id}"]`)!.closest<HTMLElement>('.row')!;
      const buttons = (e: HTMLElement) => [...e.querySelectorAll<HTMLButtonElement>('hmx-wall-ask button')];
      const press = (e: HTMLElement, label: string) => buttons(e).find((b) => b.textContent!.trim() === label)!.click();
      const settle = async (ms = 0) => (await vi.advanceTimersByTimeAsync(ms), r.f.detectChanges());
      const labels = (e: HTMLElement) => buttons(e).map((b) => b.textContent!.trim());
      const needYou = () => [...r.el.querySelectorAll('.hmx-seg button')][1].textContent!.replace(/\s+/g, ' ').trim();
      return { ...r, row, buttons, press, settle, labels, needYou, view: TestBed.inject(OverviewViewService) };
    };
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => (TestBed.inject(OverviewViewService).close(), vi.useRealTimers()));

    it('a permission is answered from its row', async () => {
      open.set([permission('k1', 'Panes')]);
      const { row, labels, press, settle, view, needYou } = setup();
      expect(row('Panes').classList).toContain('ask');
      expect(row('Panes').textContent).toContain('Bash k1');
      expect(row('Panes').querySelector('.time')!.textContent).toBe('4m');
      expect(labels(row('Panes'))).toEqual(['Allow', 'Reject']);
      expect(needYou()).toBe('Need you 2');
      press(row('Panes'), 'Allow');
      await settle();
      expect(answer.mock.calls).toEqual([['local', 'k1', { type: 'option', optionId: 'yes' }]]);
      expect(view.panel()).toBeNull();
    });

    it('two agents asking each get their own answer', async () => {
      open.set([permission('k1', 'Panes'), permission('k2', 'Cart')]);
      const { row, press, settle } = setup();
      press(row('Cart'), 'Reject');
      await settle(400);
      press(row('Panes'), 'Allow');
      expect(answer.mock.calls.map((c) => [c[1], c[2]])).toEqual([['k2', { type: 'option', optionId: 'no' }], ['k1', { type: 'option', optionId: 'yes' }]]);
    });

    it('one click, one answer', async () => {
      let land: (r: 'answered') => void = () => {};
      answer.mockImplementation(() => new Promise((r) => (land = r)));
      open.set([permission('k1', 'Panes'), permission('k2', 'Panes')]);
      const { f, row, buttons, press, settle } = setup();
      press(row('Panes'), 'Allow');
      f.detectChanges();
      expect(buttons(row('Panes')).every((b) => b.disabled)).toBe(true);
      press(row('Panes'), 'Allow');
      // The next question takes its place: a double click must not answer that one.
      open.set([permission('k2', 'Panes')]);
      land('answered');
      await settle();
      press(row('Panes'), 'Allow');
      expect(answer).toHaveBeenCalledTimes(1);
      await settle(500);
      press(row('Panes'), 'Allow');
      expect(answer).toHaveBeenLastCalledWith('local', 'k2', { type: 'option', optionId: 'yes' });
    });

    it('a double click never answers the row that moves up into its place', async () => {
      answer.mockImplementation(async (_c, key) => (open.update((l) => l.filter((a) => a.q.key !== key)), 'answered'));
      open.set([ticket(), ticket({ key: 't2', from: 'T-88', ticketId: 88 })]);
      const { el, buttons, press, settle } = setup();
      const top = () => el.querySelector<HTMLElement>('.row.ticket')!;
      press(top(), 'Approve');
      await settle();
      expect(top().textContent).toContain('T-88');
      expect(buttons(top()).every((b) => b.disabled)).toBe(true);
      press(top(), 'Approve');
      await settle(400);
      expect(answer.mock.calls.map((c) => c[1])).toEqual(['t1']);
      // The second press of a slower double click.
      buttons(top())[0].dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 2 }));
      expect(answer).toHaveBeenCalledTimes(1);
      press(top(), 'Approve');
      expect(answer).toHaveBeenLastCalledWith('local', 't2', { type: 'approve' });
    });

    it('nor the next agent’s under Need you, though its list came before the reply', async () => {
      answer.mockImplementation(() => new Promise(() => {}));
      open.set([permission('k1', 'Panes'), permission('k2', 'Cart')]);
      const { row, press, show, settle } = setup();
      show('Need you');
      press(row('Panes'), 'Allow');
      open.set([permission('k2', 'Cart')]);
      await settle();
      press(row('Cart'), 'Allow');
      expect(answer).toHaveBeenCalledTimes(1);
      await settle(400);
      press(row('Cart'), 'Allow');
      expect(answer).toHaveBeenLastCalledWith('local', 'k2', { type: 'option', optionId: 'yes' });
    });

    it('says when it was already answered, for 4 s', async () => {
      answer.mockImplementation(async () => (open.set([]), 'gone'));
      open.set([permission('k1', 'Panes'), ticket()]);
      const { el, row, press, settle, show } = setup();
      show('Need you');
      press(row('Panes'), 'Allow');
      await settle();
      expect(row('Panes').textContent).toContain('Already answered');
      await settle(4_000);
      expect(el.textContent).not.toContain('Already answered');
      open.set([ticket()]);
      await settle(400);
      press(el.querySelector<HTMLElement>('.row.ticket')!, 'Approve');
      await settle();
      expect(el.querySelector('.row.ticket')!.textContent).toContain('Already answered');
      await settle(4_000);
      expect(el.querySelector('.row.ticket')).toBeNull();
    });

    it('the keyboard stays in the row it answered', async () => {
      open.set([permission('k1', 'Panes')]);
      const { f, row, buttons, settle } = setup();
      document.body.appendChild(f.nativeElement);
      answer.mockImplementation(async () => (open.set([]), 'answered'));
      buttons(row('Panes'))[0].focus();
      buttons(row('Panes'))[0].click();
      await settle(500);
      expect((document.activeElement as HTMLElement).dataset['agent']).toBe('Panes');
      f.nativeElement.remove();
    });

    it('a failure says why, and the buttons come back', async () => {
      answer.mockRejectedValue('the board is not ready');
      open.set([permission('k1', 'Panes')]);
      const { row, buttons, press, settle } = setup();
      press(row('Panes'), 'Allow');
      await settle(400);
      expect(row('Panes').querySelector('[role=status]')!.textContent).toContain('the board is not ready');
      expect(buttons(row('Panes')).some((b) => b.disabled)).toBe(false);
    });

    it('a subagent’s question starts with its name, and says how many more wait', () => {
      open.set([permission('k1', 'sub'), permission('k2', 'Panes', { askedMs: NOW })]);
      const list = [ws('hmux', [agent('Panes', { status: 'running' }), agent('sub', { name: 'tests', parentId: 'Panes' })])];
      const { row } = setup(list);
      expect(row('Panes').querySelector('.q')!.textContent).toContain('tests: Bash k1');
      expect(row('Panes').textContent).toContain('+1 more');
    });

    it('Other… and Answer… open the panel, which then has the buttons', () => {
      open.set([choice('k1', 'Panes'), choice('k2', 'Cart', 2)]);
      const { f, row, labels, press, view } = setup();
      expect(labels(row('Panes'))).toEqual(['First', 'Other…']);
      expect(labels(row('Cart'))).toEqual(['Answer…']);
      // The panel itself is not under test: only that it is asked for.
      vi.spyOn(view, 'show').mockImplementation((id) => view.panel.set(id));
      f.componentRef.setInput('workspaces', LIST.map((w) => ({ ...w, agents: w.agents.map((a) => ({ ...a, kind: 'shell' as const })) })));
      f.detectChanges();
      press(row('Panes'), 'Other…');
      expect(view.panel()).toBe('Panes');
      f.detectChanges();
      expect(labels(row('Panes'))).toEqual([]);
      expect(row('Panes').textContent).toContain('Which one?');
      press(row('Cart'), 'Answer…');
      expect(view.panel()).toBe('Cart');
      expect(answer).not.toHaveBeenCalled();
    });

    it('a ticket has its own row, first in its box, and is counted once', () => {
      open.set([ticket()]);
      const { f, box, row, labels, press, needYou } = setup();
      const first = box('hmux').querySelector<HTMLElement>('.row')!;
      expect(first.textContent).toContain('T-87');
      expect(first.textContent).toContain('Find bar');
      expect(first.textContent).toContain('Ship it?');
      expect(labels(first)).toEqual(['Approve', 'Request changes…']);
      expect(needYou()).toBe('Need you 1');
      expect(row('Tickets').classList).not.toContain('ask');
      const opened: unknown[] = [];
      f.componentInstance.openTicket.subscribe((t) => opened.push(t));
      press(first, 'Request changes…');
      first.querySelector<HTMLElement>('.pick')!.click();
      expect(opened).toEqual([{ workspaceId: 'hmux', ticketId: 87 }, { workspaceId: 'hmux', ticketId: 87 }]);
      press(first, 'Approve');
      expect(answer).toHaveBeenCalledWith('local', 't1', { type: 'approve' });
    });

    it('a ticket’s agent with a card of its own is amber too', () => {
      open.set([ticket(), permission('k1', 'Tickets')]);
      const { row, needYou } = setup();
      expect(row('Tickets').classList).toContain('ask');
      expect(needYou()).toBe('Need you 2');
    });

    it('a plan change is only reviewed, another question only answered', () => {
      open.set([ticket({ planChange: true }), ticket({ key: 't2', approval: false })]);
      const { el, labels } = setup();
      expect([...el.querySelectorAll<HTMLElement>('.row.ticket')].map(labels)).toEqual([['Review…'], ['Answer…']]);
    });

    it('the filter’s text finds a ticket by its number and its title', () => {
      open.set([ticket()]);
      const { f, el } = setup();
      const type = (t: string) => {
        const i = el.querySelector<HTMLInputElement>('.find input')!;
        i.value = t;
        i.dispatchEvent(new Event('input'));
        f.detectChanges();
        return el.querySelectorAll('.row.ticket').length;
      };
      expect([type('t-87'), type('find'), type('nothing')]).toEqual([1, 1, 0]);
    });

    it('a terminal that asks is opened, and so is a chat whose machine cannot say what it asks', () => {
      const list = [ws('hmux', [agent('cc', { kind: 'claude', status: 'needs_you' }), agent('chat', { status: 'needs_you' })]), ws('r', [agent('old', { status: 'needs_you' })], { connectionId: 'r1' })];
      const { f, row, labels, press } = setup(list);
      expect(row('cc').textContent).toContain('Needs permission: Bash');
      expect(labels(row('cc'))).toEqual(['Open']);
      expect(labels(row('chat'))).toEqual([]);
      expect(labels(row('old'))).toEqual(['Open']);
      const opened: string[] = [];
      f.componentInstance.openAgent.subscribe((id) => opened.push(id));
      press(row('cc'), 'Open');
      expect(opened).toEqual(['cc']);
    });

    it('long labels wrap inside the row', () => {
      open.set([permission('k1', 'Panes', { options: [{ id: 'yes', label: 'x'.repeat(200), kind: 'allow_once' }] })]);
      const { f, row, buttons } = setup();
      document.body.appendChild(f.nativeElement);
      const css = getComputedStyle(buttons(row('Panes'))[0]);
      expect([css.whiteSpace, css.overflowWrap, css.maxWidth]).toEqual(['normal', 'anywhere', '100%']);
      f.nativeElement.remove();
    });
  });
});
