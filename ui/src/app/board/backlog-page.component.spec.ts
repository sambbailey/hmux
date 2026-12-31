import { loadMessageEditor } from '../message-box.component';
import { boxField } from '../message-box.testing';
import { Component, input, output, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, PlanStepDto, TicketDto } from '../api.service';
import { clearStartPicks } from '../chat-footer.component';
import { ChatDrafts, ChatPaneComponent } from '../chat-pane.component';
import { setClaudeModels } from '../model';
import { DEFAULT_SETTINGS } from '../settings';
import { VoiceEvent } from '../voice';
import { VoiceService } from '../voice.service';
import { WorkspaceStore } from '../workspace-store';
import { BacklogPageComponent } from './backlog-page.component';
import { AUTOSAVE_MS } from './ticket-editor.service';
import { TICKET_TABS_STORAGE, TicketTabsService } from './ticket-tabs.service';

@Component({ selector: 'hmx-chat-pane', template: '<ng-content />' })
class StubChat {
  agent = input.required<AgentDto>();
  active = input(true);
  embedded = input(false);
  boxOnly = input(false);
  placeholder = input<string | null>(null);
  mock = input(false);
  openMock = output<void>();
  sent = output<void>();
  draftChange = output<boolean>();
  scrolledUp = output<boolean>();
  taken = { text: '', files: [] as string[] };
  takeDraft = () => this.taken;
  focused = 0;
  focus = () => void this.focused++;
}

const step = (n: number): PlanStepDto => ({ n, title: `Step ${n}`, files: ['a.rs'], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '' }) as PlanStepDto;
function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 7, title: 'Fix it', description: '', acceptance: '', state: 'backlog', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: true, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 1, agentId: null, branch: null, diffStat: null, checksFailing: false, retries: 0,
    design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}
const agent = (status = 'idle'): AgentDto => ({ id: 'pl1', name: 'Planning', status, kind: 'acp', planOf: 'T-7' }) as AgentDto;

interface Opts {
  t?: TicketDto | null;
  agents?: AgentDto[];
  api?: Record<string, unknown>;
  before?: () => void;
}

async function setup(opts: Opts = {}) {
  localStorage.clear();
  const t = opts.t === undefined ? ticket() : opts.t;
  const store: Record<string, string> = {};
  const workspaces = signal([{ id: 'w', agents: opts.agents ?? [] }]);
  const setAgents = (...agents: AgentDto[]) => workspaces.set([{ id: 'w', agents }]);
  const calls: string[] = [];
  const log = <T>(name: string, value: T) => vi.fn(async (..._a: unknown[]) => (calls.push(name), value));
  const api = {
    ticketDetail: vi.fn(async () => ({ ticket: t, run: null, checks: [], events: [], planAgent: null })),
    ticketCreate: log('create', ticket({ id: 42 })),
    ticketPlanOpen: log('planOpen', 'pl1'),
    ticketPlanApprove: log('approve', null as string | null),
    ticketStart: log('start', null as string | null),
    ticketUpdate: log('update', undefined),
    ticketPark: log('park', undefined),
    ticketReady: log('ready', undefined),
    ticketDelete: log('delete', undefined),
    acpPrompt: log('prompt', undefined),
    chatCopy: log('copy', '/copy'),
    openTicketMock: log('mock', undefined),
    boardState: vi.fn(async () => ({ tickets: t ? [t] : [] })),
    onBoardChanged: vi.fn(async () => () => {}),
    onFileDrop: vi.fn(async () => () => {}),
    getSettings: vi.fn(async () => ({ ...DEFAULT_SETTINGS })),
    onSettingsChanged: vi.fn(async () => () => {}),
    onAcpConfigError: vi.fn(async () => () => {}),
    boardConfigGet: vi.fn(async () => ({ effective: { planner_model: 'claude-opus-5-5', planner_effort: 'high' }, overridden: [] })),
    imagePreview: vi.fn(async () => ''),
    ...opts.api,
  };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: WorkspaceStore, useValue: { workspaces, workspaceOf: () => workspaces()[0], agentById: (id: string) => workspaces()[0].agents.find((a) => a.id === id) ?? null } },
      { provide: TICKET_TABS_STORAGE, useValue: { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => (store[k] = v), removeItem: (k: string) => delete store[k] } },
    ],
  });
  TestBed.overrideComponent(BacklogPageComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
  const tabs = TestBed.inject(TicketTabsService);
  tabs.open('w', t?.id ?? 0);
  opts.before?.();
  const f = TestBed.createComponent(BacklogPageComponent);
  f.componentRef.setInput('workspaceId', 'w');
  f.componentRef.setInput('ticketId', t?.id ?? 0);
  f.componentRef.setInput('ticket', t);
  const el = f.nativeElement as HTMLElement;
  document.body.appendChild(el);
  const settle = async () => {
    for (let i = 0; i < 4; i++) {
      f.detectChanges();
      await f.whenStable();
      await new Promise((r) => setTimeout(r));
    }
    f.detectChanges();
  };
  await settle();
  const button = (name: string) => [...el.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent!.trim()) === name) as HTMLButtonElement;
  const field = (name: string) => el.querySelector(`textarea[aria-label="${name}"]`) as HTMLTextAreaElement;
  const msg = () => boxField(el);
  const write = (name: string, v: string) => {
    if (name === 'Message Claude') {
      msg().el.focus();
      msg().type(v);
      return;
    }
    field(name).focus();
    field(name).value = v;
    field(name).dispatchEvent(new Event('input'));
  };
  const chat = () => f.debugElement.query(By.directive(StubChat))?.componentInstance as StubChat | undefined;
  const cmdEnter = (from: Element = field('Title') ?? el.querySelector('hmx-ticket-bar')) => from.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }));
  const line = () => el.querySelector('.hmx-dockline')?.textContent?.trim() ?? '';
  const status = () => el.querySelector('hmx-ticket-bar .st')?.textContent?.trim();
  const show = async (next: TicketDto) => {
    f.componentRef.setInput('ticketId', next.id);
    f.componentRef.setInput('ticket', next);
    await settle();
  };
  const view = () => el.querySelector('.page')!.getAttribute('data-view');
  const click = async (name: string) => {
    button(name).click();
    await settle();
  };
  return { f, el, api, tabs, calls, settle, button, click, field, msg, write, chat, cmdEnter, line, status, show, view, setAgents };
}

const BOARD = '[@Board](agent:a1/Board)';

describe('BacklogPageComponent', () => {
  it('a ticket on its way says so, and cannot be started', async () => {
    const { el } = await setup({ t: ticket({ moving: { machine: 'devbox', out: true } }) });
    expect(el.querySelector('hmx-ticket-bar')!.textContent).toContain('Moving to devbox');
    expect(el.querySelector<HTMLButtonElement>('hmx-ticket-bar .primary')!.disabled).toBe(true);
  });

  beforeAll(() => loadMessageEditor());
  beforeEach(() => clearStartPicks());
  afterEach(() => {
    document.body.replaceChildren();
    vi.useRealTimers();
  });

  it('a blank page asks what needs to happen, with the caret in Claude’s box', async () => {
    const { msg, status, button, field, el, view } = await setup({ t: null });
    expect(view()).toBe('start');
    expect(status()).toBe('New ticket');
    expect(el.querySelector('h1')!.textContent).toBe('What needs to happen?');
    expect(el.textContent).not.toContain('T-0');
    expect(button('Start').disabled).toBe(true);
    expect(button('Send').disabled).toBe(true);
    expect(button('More')).toBeUndefined();
    expect(button('Write it myself')).toBeDefined();
    expect(field('Title')).toBeNull();
    expect(document.activeElement).toBe(msg().el);
  });

  it('Write it myself: the title has the caret, and what was said is the detail', async () => {
    const { msg, write, click, field, view, settle } = await setup({ t: null });
    write('Message Claude', 'snooze a toast');
    await settle();
    await click('Write it myself');
    expect(view()).toBe('ticket');
    expect(document.activeElement).toBe(field('Title'));
    expect(field('Detail').value).toBe('snooze a toast');
    expect(msg().value).toBe('');
  });

  it('names a sub-task T-<epic>.<n> in its header', async () => {
    const { el } = await setup({ t: ticket({ parentId: 1, subtaskIndex: 2 }) });
    expect(el.querySelector('.tid')!.textContent).toBe('T-1.2');
  });

  it('becomes T-42 without losing the field, its focus or its caret', async () => {
    const { f, el, field, write, settle, status, tabs, api, show, click } = await setup({ t: null });
    await click('Write it myself');
    const title = field('Title');
    write('Title', 'Snooze a toast');
    title.setSelectionRange(3, 3);
    await new Promise((r) => setTimeout(r, AUTOSAVE_MS + 50));
    await settle();
    expect(api.ticketCreate).toHaveBeenCalledTimes(1);
    expect(tabs.active()).toEqual({ ws: 'w', id: 42 });
    f.componentRef.setInput('ticketId', 42);
    await settle();
    expect(el.querySelector('.tid')!.textContent).toBe('T-42');
    expect(status()).toBe('Saved draft');
    await show(ticket({ id: 42, title: 'Snooze a toast' }));
    expect(field('Title')).toBe(title);
    expect(document.activeElement).toBe(title);
    expect(title.selectionStart).toBe(3);
  });

  it('reads Queued once it is in the queue', async () => {
    const { status } = await setup({ t: ticket({ proposed: false }) });
    expect(status()).toBe('Queued');
  });

  it('has one primary button: Start, then Approve and start once there is a plan', async () => {
    const { el, button, show } = await setup();
    expect(button('Start').disabled).toBe(false);
    expect(el.querySelectorAll('.primary').length).toBe(1);
    await show(ticket({ plan: [step(1)], updatedMs: 2 }));
    expect(button('Approve and start').disabled).toBe(false);
    expect(el.querySelectorAll('.primary').length).toBe(1);
  });

  it('waits while Claude works', async () => {
    const { button } = await setup({ agents: [agent('running')] });
    expect(button('Start').disabled).toBe(true);
  });

  it('⌘↵ saves first, then starts, once', async () => {
    const { write, cmdEnter, settle, calls } = await setup();
    write('Detail', 'more');
    cmdEnter();
    cmdEnter();
    await settle();
    expect(calls).toEqual(['update', 'start']);
  });

  it('⌘↵ approves a plan', async () => {
    const { cmdEnter, settle, calls } = await setup({ t: ticket({ plan: [step(1)] }) });
    cmdEnter();
    await settle();
    expect(calls).toEqual(['approve']);
  });

  it('⌘↵ does nothing while a message is unsent, in either box', async () => {
    const a = await setup();
    a.write('Message Claude', 'wait');
    await a.settle();
    a.cmdEnter();
    await a.settle();
    expect(a.calls).toEqual([]);
    TestBed.resetTestingModule();
    const b = await setup({ agents: [agent()] });
    b.chat()!.draftChange.emit(true);
    b.cmdEnter();
    await b.settle();
    expect(b.calls).toEqual([]);
  });

  it('⌘↵ does not start from the delete question', async () => {
    const { el, button, cmdEnter, settle, calls } = await setup();
    button('More').click();
    await settle();
    button('Delete ticket').click();
    await settle();
    cmdEnter(el.querySelector('hmx-confirm-dialog button')!);
    await settle();
    expect(calls).toEqual([]);
  });

  it('a start that has to wait says so and disables the button', async () => {
    const { button, settle, line, write } = await setup({ api: { ticketStart: vi.fn(async () => 'Queued behind T-3') } });
    button('Start').click();
    await settle();
    expect(line()).toContain('Queued behind T-3');
    expect(button('Start').disabled).toBe(true);
    write('Detail', 'one more thing');
    await settle();
    expect(line()).toBe('');
    expect(button('Start').disabled).toBe(false);
  });

  it('a start that has to wait shows in place of Plan ready', async () => {
    const { click, chat, line } = await setup({ agents: [agent()], t: ticket({ plan: [step(1)] }), api: { ticketPlanApprove: vi.fn(async () => 'Queued behind T-3') } });
    expect(line()).toContain('Plan ready');
    expect(chat()!.placeholder()).toBe('Ask for a change…');
    await click('Approve and start');
    expect(line()).toContain('Queued behind T-3');
  });

  it('a start that fails says why', async () => {
    const { button, settle, line } = await setup({ api: { ticketStart: vi.fn().mockRejectedValue(new Error('no git here')) } });
    button('Start').click();
    await settle();
    expect(line()).toContain('no git here');
    expect(button('Start').disabled).toBe(false);
  });

  it.each([[[]], [[agent()]]])('a failed save says so, with Try again', async (agents) => {
    const ticketUpdate = vi.fn().mockRejectedValueOnce(new Error('disk full')).mockResolvedValue(undefined);
    const { write, field, settle, line, button, click, calls } = await setup({ agents, api: { ticketUpdate } });
    if (agents.length) await click('Open ticket');
    write('Detail', 'more');
    field('Detail').blur();
    await settle();
    expect(line()).toContain('disk full');
    expect(field('Detail').value).toBe('more');
    button('Try again').click();
    await settle();
    expect(ticketUpdate).toHaveBeenCalledTimes(2);
    expect(line()).toBe('');
    expect(calls).toEqual([]);
  });

  it('planning from a blank page makes the message the detail, not a chat message', async () => {
    const { write, button, click, settle, api, calls, chat, field, f, el } = await setup({ t: null });
    write('Message Claude', 'let me snooze a toast');
    await settle();
    button('Send').click();
    await settle();
    expect(calls).toEqual(['create', 'planOpen']);
    expect(api.ticketCreate.mock.calls[0]).toEqual(['w', 'let me snooze a toast', 'let me snooze a toast', '', [], true, 'task', undefined, true]);
    f.componentRef.setInput('ticketId', 42);
    await settle();
    expect(chat()!.agent().id).toBe('pl1');
    expect(chat()!.boxOnly()).toBe(false);
    expect(el.querySelector('.tline')!.textContent).toContain('Naming…');
    await click('Open ticket');
    expect(field('Title').placeholder).toBe('Naming…');
    expect(field('Title').value).toBe('');
  });

  it('planning a saved ticket saves it, opens Claude, then sends the message', async () => {
    const { write, button, settle, api, calls } = await setup();
    write('Detail', 'more');
    write('Message Claude', 'keep it small');
    await settle();
    button('Send').click();
    await settle();
    expect(calls).toEqual(['update', 'planOpen', 'prompt']);
    expect(api.acpPrompt).toHaveBeenCalledWith('pl1', 'keep it small', []);
    expect(TestBed.inject(ChatDrafts).get('w:7')).toBe('');
  });

  it('planning with no message sends none', async () => {
    const { button, settle, calls } = await setup();
    button('Send').click();
    await settle();
    expect(calls).toEqual(['planOpen']);
  });

  it('Claude that cannot start keeps the message and can be tried again', async () => {
    const ticketPlanOpen = vi.fn().mockRejectedValueOnce(new Error('x')).mockResolvedValue('pl1');
    const { msg, write, button, settle, line, field, api, chat } = await setup({ api: { ticketPlanOpen } });
    write('Message Claude', 'keep it small');
    await settle();
    button('Send').click();
    await settle();
    expect(line()).toContain('Claude couldn’t start. Your ticket is saved.');
    expect(msg().value).toBe('keep it small');
    button('Try again').click();
    await settle();
    expect(api.acpPrompt).toHaveBeenCalledExactlyOnceWith('pl1', 'keep it small', []);
    expect(chat()).toBeDefined();
  });

  it('Claude that cannot start leaves the ticket with a title, not Naming…', async () => {
    const { write, button, settle, field, el } = await setup({ t: null, api: { ticketPlanOpen: vi.fn().mockRejectedValue(new Error('x')) } });
    write('Message Claude', 'snooze a toast');
    await settle();
    button('Send').click();
    await settle();
    expect(el.textContent).not.toContain('Naming');
    expect(field('Title').placeholder).not.toContain('Naming');
    expect(field('Title').value).toBe('snooze a toast');
  });

  it('Start takes the unsent message along in the detail', async () => {
    const { write, button, settle, api, calls } = await setup({ t: ticket({ description: 'Why' }) });
    write('Message Claude', 'also handle dark mode');
    await settle();
    button('Start').click();
    await settle();
    expect(api.ticketUpdate).toHaveBeenCalledWith('w', 7, { description: 'Why\n\nalso handle dark mode' });
    expect(calls.indexOf('update')).toBeLessThan(calls.indexOf('start'));
  });

  it('⌘↵ does not start over an image Claude has not been sent', async () => {
    const { settle, cmdEnter, api } = await setup({ before: () => TestBed.inject(ChatDrafts).setFiles('w:7', ['/a.png']) });
    cmdEnter();
    await settle();
    expect(api.ticketStart).not.toHaveBeenCalled();
  });

  it('what is typed while Claude starts waits in the chat box', async () => {
    let open!: (id: string) => void;
    const { write, button, settle, api, chat } = await setup({ api: { ticketPlanOpen: vi.fn(() => new Promise<string>((r) => (open = r))) } });
    write('Message Claude', 'keep it small');
    await settle();
    button('Send').click();
    await settle();
    write('Message Claude', 'keep it small and quiet');
    await settle();
    open('pl1');
    await settle();
    expect(api.acpPrompt).toHaveBeenCalledExactlyOnceWith('pl1', 'keep it small', []);
    expect(chat()).toBeDefined();
    expect(TestBed.inject(ChatDrafts).get('pl1')).toBe('and quiet');
  });

  it('what is typed after a brief waits in the chat box too', async () => {
    let open!: (id: string) => void;
    const { write, button, settle } = await setup({ t: null, api: { ticketPlanOpen: vi.fn(() => new Promise<string>((r) => (open = r))) } });
    write('Message Claude', 'snooze a toast');
    await settle();
    button('Send').click();
    await settle();
    write('Message Claude', 'ten minutes');
    await settle();
    open('pl1');
    await settle();
    expect(TestBed.inject(ChatDrafts).get('pl1')).toBe('ten minutes');
  });

  it('cannot be queued while Claude is working on it', async () => {
    const { button, settle, el } = await setup({ agents: [agent('running')] });
    el.querySelector<HTMLButtonElement>('hmx-ticket-menu button')!.click();
    await settle();
    expect(button('Queue for later')).toBeUndefined();
  });

  it('a message that does not reach Claude waits in the chat box', async () => {
    const { write, button, settle } = await setup({ api: { acpPrompt: vi.fn().mockRejectedValue(new Error('x')) } });
    write('Message Claude', 'keep it small');
    await settle();
    button('Send').click();
    await settle();
    expect(TestBed.inject(ChatDrafts).get('pl1')).toBe('keep it small');
  });

  it('planning or messaging Claude takes a queued ticket out of the queue first', async () => {
    const a = await setup({ t: ticket({ proposed: false }) });
    a.button('Send').click();
    await a.settle();
    expect(a.calls).toEqual(['park', 'planOpen']);
    TestBed.resetTestingModule();
    const b = await setup({ t: ticket({ proposed: false }), agents: [agent()] });
    b.chat()!.sent.emit();
    expect(b.calls).toEqual(['park']);
    TestBed.resetTestingModule();
    const c = await setup({ agents: [agent()] });
    c.chat()!.sent.emit();
    expect(c.calls).toEqual([]);
  });

  it('says where hmux planning stands', async () => {
    const { status, show } = await setup({ t: ticket({ autoPlan: 'queued' }) });
    expect(status()).toBe('Waiting to be planned');
    await show(ticket({ autoPlan: 'planning' }));
    expect(status()).toBe('Planning');
    await show(ticket({ autoPlan: 'asking' }));
    expect(status()).toBe('Needs your answer');
    await show(ticket({ autoPlan: 'failed' }));
    expect(status()).toBe('Couldn’t plan');
    await show(ticket({ autoPlan: 'ready', proposed: false }));
    expect(status()).toBe('Needs your approval');
    await show(ticket({ autoPlan: 'queued', proposed: false, startsAfter: 3, waiting: true }));
    expect(status()).toBe('Waiting for T-3');
  });

  const why = 'hmux could not check this plan: the check failed twice. Read it before you approve.';
  const waiting = () => ticket({ autoPlan: 'ready', autoPlanWhy: why, proposed: false, design: 'd', plan: [step(1)], planStage: 'approve' });

  it('says why a plan waits for approval, with or without its planner', async () => {
    for (const agents of [[agent()], []]) {
      const { el, line, button } = await setup({ t: waiting(), agents });
      expect(line()).toContain(why);
      expect(line()).not.toContain('Plan ready');
      expect(el.querySelector('.hmx-dockline')!.classList.contains('full')).toBe(true);
      expect(el.querySelector('.hmx-dockline .dot')!.getAttribute('data-kind')).toBe('ask');
      expect(button('Approve and start').disabled).toBe(false);
      el.remove();
      TestBed.resetTestingModule();
    }
  });

  it('offers Open ticket beside why it waits while planning shows', async () => {
    const b = await setup({ t: waiting(), agents: [agent()] });
    await b.click('Back to planning');
    expect(b.view()).toBe('planning');
    expect(b.line()).toContain(why);
    expect(b.button('Open ticket')).toBeTruthy();
  });

  it('leaves the planner’s question to its chat’s card, and says it only when the chat is gone', async () => {
    const question = 'Start containers without asking?\nKeep the old store?';
    const t = ticket({ proposed: false, autoPlan: 'asking', autoPlanQuestion: question });
    const a = await setup({ t, agents: [agent('needs_you')] });
    expect(a.el.textContent).not.toContain('Start containers');
    expect(a.el.textContent).not.toContain('Plan ready');
    TestBed.resetTestingModule();
    const b = await setup({ t, agents: [] });
    expect(b.line()).toContain(question);
    expect(b.el.querySelector('.hmx-dockline')!.classList.contains('full')).toBe(true);
  });

  it('answering the planner’s question leaves the ticket in the queue', async () => {
    const a = await setup({ t: ticket({ proposed: false, autoPlan: 'asking' }), agents: [agent('needs_you')] });
    a.chat()!.sent.emit();
    expect(a.calls).toEqual([]);
  });

  it('opened to plan, it plans straight away, once', async () => {
    const a = await setup({ before: () => TestBed.inject(TicketTabsService).open('w', 7, { plan: true }) });
    expect(a.calls).toEqual(['planOpen']);
    TestBed.resetTestingModule();
    const b = await setup({
      t: null,
      before: () => {
        TestBed.inject(ChatDrafts).set(TestBed.inject(TicketTabsService).keyOf('w', 0), 'an idea');
        TestBed.inject(TicketTabsService).openNew('w', { plan: true });
      },
    });
    expect(b.calls).toEqual(['create', 'planOpen']);
  });

  it('⋯ queues a parked draft with no plan, and nothing else', async () => {
    const a = await setup();
    a.button('More').click();
    await a.settle();
    a.button('Queue for later').click();
    await a.settle();
    expect(a.calls).toEqual(['ready']);
    for (const t of [ticket({ proposed: false }), ticket({ plan: [step(1)] })]) {
      TestBed.resetTestingModule();
      const b = await setup({ t });
      b.button('More').click();
      await b.settle();
      expect(b.button('Queue for later')).toBeUndefined();
      expect(b.button('Delete ticket')).toBeDefined();
    }
  });

  it('⋯ deletes after a question, and closes the tab', async () => {
    const { button, settle, calls, tabs, el } = await setup();
    button('More').click();
    await settle();
    button('Delete ticket').click();
    await settle();
    expect(calls).toEqual([]);
    ([...el.querySelectorAll('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === 'Delete') as HTMLButtonElement).click();
    await settle();
    expect(calls).toEqual(['delete']);
    expect(tabs.tabs('w')).toEqual([]);
  });

  it('planning: one line of the ticket over the chat', async () => {
    const { el, view, chat, show, field } = await setup({ agents: [agent('running')] });
    const tline = () => [...el.querySelector('.tline')!.children].map((c) => c.textContent!.trim()).join(' ');
    expect(view()).toBe('planning');
    expect(chat()!.boxOnly()).toBe(false);
    expect(field('Title')).toBeNull();
    expect(tline()).toBe('Fix it No checks yet Open ticket');
    await show(ticket({ acceptance: 'One\n\n  \n', updatedMs: 2 }));
    expect(tline()).toBe('Fix it 1 check Open ticket');
    await show(ticket({ acceptance: 'One\nTwo\nThree', updatedMs: 3 }));
    expect(tline()).toBe('Fix it 3 checks Open ticket');
  });

  describe('the ticket\'s mock', () => {
    const withMock = (t: TicketDto, path: string | null = '/m.html') => vi.fn(async () => ({ ticket: { ...t, mockPath: path }, run: null, checks: [], events: [], planAgent: null }));

    it('tells the chat when its ticket has a mock', async () => {
      const { chat, api, calls, settle } = await setup({ agents: [agent('running')], api: { ticketDetail: withMock(ticket()) } });
      expect(chat()!.mock()).toBe(true);
      chat()!.openMock.emit();
      await settle();
      expect(api.openTicketMock).toHaveBeenCalledExactlyOnceWith('w', 7);
      expect(calls).toEqual(['mock']);
    });

    it('a mock saved while the page is open shows without a reload', async () => {
      let changed: (e: { workspaceId: string }) => void = () => {};
      const detail = withMock(ticket(), null);
      const { chat, settle } = await setup({
        agents: [agent('running')],
        api: { ticketDetail: detail, onBoardChanged: vi.fn(async (cb: typeof changed) => ((changed = cb), () => {})) },
      });
      expect(chat()!.mock()).toBe(false);
      detail.mockImplementation(withMock(ticket()));
      changed({ workspaceId: 'w' });
      await settle();
      expect(chat()!.mock()).toBe(true);
    });

    it('another ticket does not keep the last one\'s mock', async () => {
      const detail = withMock(ticket());
      const other = { ...agent('running'), id: 'pl2', planOf: 'T-8' } as AgentDto;
      const { chat, show } = await setup({ agents: [agent('running'), other], api: { ticketDetail: detail } });
      expect(chat()!.mock()).toBe(true);
      detail.mockImplementation(() => new Promise(() => {}));
      await show(ticket({ id: 8 }));
      expect(chat()?.agent().id).toBe('pl2');
      expect(chat()!.mock()).toBe(false);
    });

    it('the Design link shows from the detail', async () => {
      const t = ticket({ design: 'Layout A' });
      const { click, api } = await setup({ t, agents: [agent('running')], api: { ticketDetail: withMock(t) } });
      await click('Open ticket');
      await click('Open mock');
      expect(api.openTicketMock).toHaveBeenCalledExactlyOnceWith('w', 7);
    });

    it('says why the mock did not open', async () => {
      const { chat, settle, line } = await setup({
        agents: [agent('running')],
        api: { ticketDetail: withMock(ticket()), openTicketMock: vi.fn().mockRejectedValue(new Error('T-7 has no mock')) },
      });
      chat()!.openMock.emit();
      await settle();
      expect(line()).toContain('T-7 has no mock');
    });
  });

  it('Open ticket unfolds it over the same chat; Esc folds it and stops nothing', async () => {
    const { chat, click, field, write, settle, view, button } = await setup({ agents: [agent('running')] });
    const pane = chat();
    await click('Open ticket');
    expect(view()).toBe('planning');
    write('Done when', 'It works');
    await settle();
    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    field('Done when').dispatchEvent(esc);
    await settle();
    expect(esc.defaultPrevented).toBe(true);
    expect(field('Done when')).toBeNull();
    expect(chat()).toBe(pane);
    expect(pane!.focused).toBe(1);
    await click('Open ticket');
    expect(field('Done when').value).toBe('It works');
    expect(button('Close ticket')).toBeDefined();
  });

  it('the plan is saved and Claude is done: the ticket, with the way back', async () => {
    const { chat, click, line, view, show, setAgents, settle, el, button } = await setup({ agents: [agent('running')] });
    const pane = chat();
    await show(ticket({ plan: [step(1)], updatedMs: 2 }));
    expect(view()).toBe('planning');
    expect(line()).toBe('');
    setAgents(agent());
    await settle();
    expect(view()).toBe('ticket');
    expect(chat()).toBe(pane);
    expect(pane!.boxOnly()).toBe(true);
    expect(el.querySelector('hmx-plan-steps')).not.toBeNull();
    expect(button('Approve and start')).toBeDefined();
    expect(line()).toContain('Plan ready');
    await click('Back to planning');
    expect(view()).toBe('planning');
    await click('Open ticket');
    expect(view()).toBe('ticket');
  });

  it('the plan is saved mid-sentence: the page stays, and says so', async () => {
    const { chat, click, line, view, show, setAgents, settle } = await setup({ agents: [agent('running')] });
    chat()!.draftChange.emit(true);
    await show(ticket({ plan: [step(1)], updatedMs: 2 }));
    setAgents(agent());
    await settle();
    expect(view()).toBe('planning');
    expect(line()).toContain('Plan ready');
    chat()!.draftChange.emit(false);
    await settle();
    expect(view()).toBe('planning');
    await click('Open ticket');
    expect(view()).toBe('ticket');
  });

  it('asking for a change goes back to planning until Claude is done', async () => {
    const { chat, view, setAgents, settle } = await setup({ agents: [agent()], t: ticket({ plan: [step(1)] }) });
    expect(view()).toBe('ticket');
    chat()!.sent.emit();
    await settle();
    expect(view()).toBe('planning');
    setAgents(agent('running'));
    await settle();
    expect(view()).toBe('planning');
    setAgents(agent());
    await settle();
    expect(view()).toBe('ticket');
  });

  it('a question Claude has is announced where the chat is not shown', async () => {
    const { click, line, view, setAgents, settle } = await setup({ agents: [agent('running')], t: ticket({ plan: [step(1)] }) });
    await click('Open ticket');
    expect(view()).toBe('ticket');
    expect(line()).toContain('Claude is working');
    setAgents(agent('needs_you'));
    await settle();
    expect(line()).toContain('Claude has a question');
  });

  it('a planner opens with what was picked, or with nothing when nothing was', async () => {
    setClaudeModels([{ value: 'claude-opus-5-5', name: 'Opus 5.5' }, { value: 'claude-sonnet-5-5', name: 'Sonnet 5.5' }] as Parameters<typeof setClaudeModels>[0]);
    const a = await setup({ t: null });
    const pills = () => [...a.el.querySelectorAll<HTMLElement>('hmx-option-picker')];
    expect(pills().map((p) => p.textContent)).toEqual([expect.stringContaining('Opus 5.5'), expect.stringContaining('High')]);
    pills()[0].querySelector('button')!.click();
    await a.settle();
    [...a.el.querySelectorAll<HTMLElement>('[role=option]')].find((o) => o.textContent!.includes('Sonnet'))!.click();
    await a.settle();
    expect(pills()[0].textContent).toContain('Sonnet 5.5');
    a.write('Message Claude', 'snooze a toast');
    await a.settle();
    await a.click('Send');
    expect(a.api.ticketPlanOpen.mock.calls).toEqual([['w', 42, { model: 'claude-sonnet-5-5' }]]);
    TestBed.resetTestingModule();
    const b = await setup();
    await b.click('Send');
    expect(b.api.ticketPlanOpen.mock.calls).toEqual([['w', 7]]);
    setClaudeModels([]);
  });

  it('a page saved mid-sentence keeps Claude’s box as it is', async () => {
    const { msg, f, click, write, field, settle, show, el, tabs } = await setup({ t: null });
    await click('Write it myself');
    write('Title', 'Snooze a toast');
    write('Message Claude', 'and keep it small');
    TestBed.inject(ChatDrafts).setFiles(tabs.keyOf('w', 0), ['/r/x.ts']);
    await settle();
    const box = msg().el;
    msg().select(3);
    await new Promise((r) => setTimeout(r, AUTOSAVE_MS + 50));
    f.componentRef.setInput('ticketId', 42);
    await settle();
    await show(ticket({ id: 42, title: 'Snooze a toast' }));
    expect(msg().el).toBe(box);
    expect(document.activeElement).toBe(box);
    expect([msg().value, msg().caret]).toEqual(['and keep it small', 3]);
    expect(el.querySelectorAll('.file').length).toBe(1);
  });

  const attach = (files: string[], id = 0) => () => {
    const tabs = TestBed.inject(TicketTabsService);
    TestBed.inject(ChatDrafts).setFiles(tabs.keyOf('w', id), files);
  };

  it('a file in the first message is in the ticket by its path', async () => {
    const { write, click, api, settle } = await setup({ t: null, before: attach(['/r/x.ts']) });
    write('Message Claude', 'Work on this');
    await settle();
    await click('Send');
    expect(api.ticketCreate.mock.calls[0].slice(2, 5)).toEqual(['Work on this\n\n/r/x.ts', '', []]);
    expect(api.acpPrompt).not.toHaveBeenCalled();
  });

  it('an agent in the first message goes to the planner, not into the ticket', async () => {
    const { write, click, api, settle, calls } = await setup({ t: null });
    write('Message Claude', `Work on this ${BOARD}`);
    await settle();
    await click('Send');
    expect(api.ticketCreate.mock.calls[0][2]).toBe('Work on this @Board');
    // Part of Claude's first turn, not queued after it.
    expect(calls).toEqual(['create', 'copy', 'planOpen']);
    expect(api.chatCopy).toHaveBeenCalledExactlyOnceWith({ workspaceId: 'w' }, 'a1', 'Board');
    expect(api.ticketPlanOpen).toHaveBeenCalledExactlyOnceWith('w', 42, { files: ['/copy'] });
    expect(TestBed.inject(ChatDrafts).files('pl1')).toEqual([]);
  });

  it('an agent alone is not a ticket; with words on the page it can go', async () => {
    const a = await setup({ t: null });
    a.write('Message Claude', BOARD);
    await a.settle();
    expect(a.button('Send').disabled).toBe(true);
    a.msg().el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await a.settle();
    expect(a.calls).toEqual([]);
    expect(a.view()).toBe('start');
    TestBed.resetTestingModule();
    const b = await setup();
    b.write('Message Claude', BOARD);
    await b.settle();
    expect(b.button('Send').disabled).toBe(false);
  });

  it('on a ticket with words, message, files and agents go to the planner in one', async () => {
    const { write, click, api, settle } = await setup({ before: attach(['/a.png'], 7) });
    write('Message Claude', `Look at [@x.ts](file:///r/x.ts) with ${BOARD} soon`);
    await settle();
    await click('Send');
    expect(api.acpPrompt).toHaveBeenCalledExactlyOnceWith('pl1', 'Look at [@x.ts](file:///r/x.ts) with [@copy](file:///copy) soon', ['/a.png'], ['a1']);
    expect(api.ticketUpdate).not.toHaveBeenCalled();
  });

  it('an agent whose chat cannot be read waits in the planner’s box, and the page says why', async () => {
    const { write, click, settle, line, chat } = await setup({ t: null, api: { chatCopy: vi.fn().mockRejectedValue(new Error('x')) } });
    write('Message Claude', `Work on this ${BOARD}`);
    await settle();
    await click('Send');
    expect(chat()).toBeDefined();
    expect(TestBed.inject(ChatDrafts).get('pl1')).toBe(BOARD);
    expect(line()).toContain('Couldn’t read Board’s chat');
    chat()!.sent.emit();
    await settle();
    expect(line()).not.toContain('Couldn’t read');
  });

  it('an agent is still there to send when Claude could not start the first time', async () => {
    const ticketPlanOpen = vi.fn().mockRejectedValueOnce(new Error('x')).mockResolvedValue('pl1');
    const { write, click, settle, api } = await setup({ t: null, api: { ticketPlanOpen } });
    write('Message Claude', `Work on this ${BOARD}`);
    await settle();
    await click('Send');
    await click('Try again');
    expect(ticketPlanOpen).toHaveBeenLastCalledWith('w', 42, { files: ['/copy'] });
    expect(api.acpPrompt).not.toHaveBeenCalled();
  });

  it('Write it myself keeps a file by its path and an agent by its name, where they were', async () => {
    const { write, click, settle, field } = await setup({ t: null, before: attach(['/r/x.ts']) });
    write('Message Claude', `Work on this ${BOARD}`);
    await settle();
    await click('Write it myself');
    expect(field('Detail').value).toBe('Work on this @Board\n\n/r/x.ts');
  });

  it('mentions stay where they were: in the new ticket’s words, the agent’s copy with Claude', async () => {
    const { write, click, api, settle } = await setup({ t: null });
    write('Message Claude', `Work on [@x.ts](file:///r/x.ts) with ${BOARD} soon`);
    await settle();
    await click('Send');
    expect(api.ticketCreate.mock.calls[0][2]).toBe('Work on /r/x.ts with @Board soon');
    expect(api.ticketPlanOpen).toHaveBeenCalledExactlyOnceWith('w', 42, { files: ['/copy'] });
  });

  it('a dictated first message does not come back once it is sent', async () => {
    let open!: (id: string) => void;
    let hear!: (e: VoiceEvent) => void;
    const { click, settle, tabs, api } = await setup({
      t: null,
      api: {
        ticketPlanOpen: vi.fn(() => new Promise<string>((r) => (open = r))),
        voiceStatus: async () => ({ supported: true }),
        voiceStart: async () => {},
        voiceStop: async () => {},
        voiceCancel: async () => {},
        onVoiceEvent: async (cb: typeof hear) => ((hear = cb), () => {}),
      },
    });
    const key = tabs.keyOf('w', 0);
    await TestBed.inject(VoiceService).start(key, 'composer', false);
    hear({ t: 'text', settled: '', volatile: 'snooze a toast' });
    await settle();
    await click('Send');
    expect(api.ticketCreate.mock.calls[0][2]).toBe('snooze a toast');
    hear({ t: 'text', settled: 'snooze a toast', volatile: '' });
    await settle();
    open('pl1');
    await settle();
    expect([TestBed.inject(ChatDrafts).get(key), TestBed.inject(ChatDrafts).get('pl1')]).toEqual(['', '']);
  });

  it('Esc from a field lets Claude’s later words for it show', async () => {
    const { click, field, settle, show, el } = await setup({ agents: [agent('running')] });
    await click('Open ticket');
    field('Done when').focus();
    await settle();
    // WebKit sends no blur when the focused field is removed.
    field('Done when').addEventListener('blur', (e) => e.stopImmediatePropagation(), true);
    field('Done when').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await settle();
    await show(ticket({ acceptance: 'One\nTwo', updatedMs: 5 }));
    expect(el.querySelector('.checks')!.textContent).toBe('2 checks');
  });

  it('a turn that starts while the owner is in a field waits for them', async () => {
    const { field, write, settle, setAgents, view, line } = await setup({ agents: [agent()], t: ticket({ plan: [step(1)] }) });
    write('Detail', 'half a wo');
    setAgents(agent('running'));
    await settle();
    expect(view()).toBe('ticket');
    expect(document.activeElement).toBe(field('Detail'));
    expect(line()).toContain('Claude is working');
    field('Done when').focus();
    await settle();
    expect(document.activeElement).toBe(field('Done when'));
    field('Done when').blur();
    await settle();
    expect(view()).toBe('planning');
  });

  it('picks are still there after a look at another tab', async () => {
    const a = await setup({ t: null });
    (a.f.componentInstance as unknown as { pick(c: string, v: string): void }).pick('model', 'claude-sonnet-5-5');
    a.f.destroy();
    const f = TestBed.createComponent(BacklogPageComponent);
    f.componentRef.setInput('workspaceId', 'w');
    f.componentRef.setInput('ticketId', 0);
    f.detectChanges();
    await f.whenStable();
    expect((f.componentInstance as unknown as { held(): unknown }).held()).toEqual({ model: 'claude-sonnet-5-5', effort: 'high' });
  });

  it('an agent and a screenshot on a blank page are not enough to send', async () => {
    const { f, button, write, settle } = await setup({ t: null });
    write('Message Claude', BOARD);
    (f.componentInstance as unknown as { session(): { setScreenshots(p: string[]): void } }).session().setScreenshots(['/a.png']);
    await settle();
    expect(button('Send').disabled).toBe(true);
  });
});
