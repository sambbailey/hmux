import { Component, input, output } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, PlanStepDto, TicketDto } from '../api.service';
import { ChatDrafts, ChatPaneComponent } from '../chat-pane.component';
import { WorkspaceStore } from '../workspace-store';
import { BacklogPageComponent } from './backlog-page.component';
import { AUTOSAVE_MS } from './ticket-editor.service';
import { TICKET_TABS_STORAGE, TicketTabsService } from './ticket-tabs.service';

@Component({ selector: 'hmx-chat-pane', template: '' })
class StubChat {
  agent = input.required<AgentDto>();
  active = input(true);
  embedded = input(false);
  layout = input('pane');
  placeholder = input<string | null>(null);
  readyLine = input('');
  foldReply = input(false);
  sent = output<void>();
  draftChange = output<boolean>();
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
  const agents = opts.agents ?? [];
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
    openTicketMock: log('mock', undefined),
    boardState: vi.fn(async () => ({ tickets: t ? [t] : [] })),
    onBoardChanged: vi.fn(async () => () => {}),
    onFileDrop: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async () => ''),
    ...opts.api,
  };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: WorkspaceStore, useValue: { workspaces: () => [{ id: 'w', agents }] } },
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
  const write = (name: string, v: string) => {
    field(name).focus();
    field(name).value = v;
    field(name).dispatchEvent(new Event('input'));
  };
  const chat = () => f.debugElement.query(By.directive(StubChat))?.componentInstance as StubChat | undefined;
  const cmdEnter = (from: Element = field('Title')) => from.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }));
  const line = () => el.querySelector('.hmx-dockline')?.textContent?.trim() ?? '';
  const status = () => el.querySelector('hmx-ticket-bar .st')?.textContent?.trim();
  const show = async (next: TicketDto) => {
    f.componentRef.setInput('ticketId', next.id);
    f.componentRef.setInput('ticket', next);
    await settle();
  };
  return { f, el, api, tabs, calls, settle, button, field, write, chat, cmdEnter, line, status, show };
}

describe('BacklogPageComponent', () => {
  afterEach(() => {
    document.body.replaceChildren();
    vi.useRealTimers();
  });

  it('a blank page: New ticket, nothing to start yet, caret in the title', async () => {
    const { status, button, field, el } = await setup({ t: null });
    expect(status()).toBe('New ticket');
    expect(el.textContent).not.toContain('T-0');
    expect(button('Start').disabled).toBe(true);
    expect(button('More')).toBeUndefined();
    expect(document.activeElement).toBe(field('Title'));
  });

  it('names a sub-task T-<epic>.<n> in its header', async () => {
    const { el } = await setup({ t: ticket({ parentId: 1, subtaskIndex: 2 }) });
    expect(el.querySelector('.tid')!.textContent).toBe('T-1.2');
  });

  it('becomes T-42 without losing the field, its focus or its caret', async () => {
    const { f, el, field, write, settle, status, tabs, api, show } = await setup({ t: null });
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

  it('a start that has to wait shows on the chat line while planning', async () => {
    const { button, settle, chat } = await setup({ agents: [agent()], t: ticket({ plan: [step(1)] }), api: { ticketPlanApprove: vi.fn(async () => 'Queued behind T-3') } });
    expect(chat()!.readyLine()).toBe('Plan ready');
    expect(chat()!.placeholder()).toBe('Ask for a change');
    button('Approve and start').click();
    await settle();
    expect(chat()!.readyLine()).toBe('Queued behind T-3');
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
    const { write, field, settle, line, button, calls } = await setup({ agents, api: { ticketUpdate } });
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
    const { write, button, settle, api, calls, chat, field, f } = await setup({ t: null });
    write('Message Claude', 'let me snooze a toast');
    await settle();
    button('Plan with Claude').click();
    await settle();
    expect(calls).toEqual(['create', 'planOpen']);
    expect(api.ticketCreate.mock.calls[0]).toEqual(['w', 'let me snooze a toast', 'let me snooze a toast', '', [], true, 'task', undefined, true]);
    f.componentRef.setInput('ticketId', 42);
    await settle();
    expect(chat()!.agent().id).toBe('pl1');
    expect(chat()!.layout()).toBe('dock');
    expect(field('Title').placeholder).toBe('Naming…');
    expect(field('Title').value).toBe('');
  });

  it('planning a saved ticket saves it, opens Claude, then sends the message', async () => {
    const { write, button, settle, api, calls } = await setup();
    write('Detail', 'more');
    write('Message Claude', 'keep it small');
    await settle();
    button('Plan with Claude').click();
    await settle();
    expect(calls).toEqual(['update', 'planOpen', 'prompt']);
    expect(api.acpPrompt).toHaveBeenCalledWith('pl1', 'keep it small', []);
    expect(TestBed.inject(ChatDrafts).get('w:7')).toBe('');
  });

  it('planning with no message sends none', async () => {
    const { button, settle, calls } = await setup();
    button('Plan with Claude').click();
    await settle();
    expect(calls).toEqual(['planOpen']);
  });

  it('Claude that cannot start keeps the message and can be tried again', async () => {
    const ticketPlanOpen = vi.fn().mockRejectedValueOnce(new Error('x')).mockResolvedValue('pl1');
    const { write, button, settle, line, field, api, chat } = await setup({ api: { ticketPlanOpen } });
    write('Message Claude', 'keep it small');
    await settle();
    button('Plan with Claude').click();
    await settle();
    expect(line()).toContain('Claude couldn’t start. Your ticket is saved.');
    expect(field('Message Claude').value).toBe('keep it small');
    button('Try again').click();
    await settle();
    expect(api.acpPrompt).toHaveBeenCalledExactlyOnceWith('pl1', 'keep it small', []);
    expect(chat()).toBeDefined();
  });

  it('Claude that cannot start leaves the ticket with a title, not Naming…', async () => {
    const { write, button, settle, field, el } = await setup({ t: null, api: { ticketPlanOpen: vi.fn().mockRejectedValue(new Error('x')) } });
    write('Message Claude', 'snooze a toast');
    await settle();
    button('Plan with Claude').click();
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
    button('Plan with Claude').click();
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
    button('Plan with Claude').click();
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
    button('Plan with Claude').click();
    await settle();
    expect(TestBed.inject(ChatDrafts).get('pl1')).toBe('keep it small');
  });

  it('planning or messaging Claude takes a queued ticket out of the queue first', async () => {
    const a = await setup({ t: ticket({ proposed: false }) });
    a.button('Plan with Claude').click();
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

  it('stays editable while Claude works, and folds the reply on the first edit', async () => {
    const { chat, write, field, settle } = await setup({ agents: [agent('running')] });
    expect(chat()!.foldReply()).toBe(false);
    write('Detail', 'mine');
    await settle();
    expect(chat()!.foldReply()).toBe(true);
    field('Detail').blur();
    await settle();
    expect(chat()!.foldReply()).toBe(false);
  });
});
