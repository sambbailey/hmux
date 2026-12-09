import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, PlanStepDto, TicketDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { PlanDialogComponent, ticketTitle } from './plan-dialog.component';

@Component({ selector: 'hmx-chat-pane', template: '' })
class StubChat {
  agent = input.required<AgentDto>();
  readOnly = input(false);
  active = input(true);
  embedded = input(false);
  placeholder = input<string | null>(null);
}

const step = (n: number): PlanStepDto => ({ n, title: `Step ${n}`, files: ['a.rs'], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '' });
function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 7, title: 'Fix it', description: '', acceptance: '', state: 'backlog', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null, checksFailing: false, retries: 0,
    design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}

async function setup(opts: { t?: TicketDto; planTicket?: number | null; mode?: 'plan' | 'manual'; approve?: string | null; planAgent?: string | null } = {}) {
  localStorage.clear();
  let current = opts.t ?? ticket();
  const api = {
    ticketCreate: vi.fn(async () => current),
    ticketPlanOpen: vi.fn(async () => 'pl1'),
    ticketPlanApprove: vi.fn(async () => opts.approve ?? null),
    ticketDetail: vi.fn(async () => ({ ticket: current, run: null, checks: [], events: [], planAgent: opts.planAgent === undefined ? 'pl1' : opts.planAgent })),
    onBoardChanged: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async () => 'data:image/png;base64,'),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  TestBed.overrideComponent(PlanDialogComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
  const board = TestBed.inject(BoardService);
  board.patchDraft('w1', { mode: opts.mode ?? 'plan', planTicket: opts.planTicket ?? null });
  const f = TestBed.createComponent(PlanDialogComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('workspaceName', 'agmen');
  const approved = vi.fn();
  f.componentInstance.approved.subscribe(approved);
  f.detectChanges();
  await f.whenStable();
  f.detectChanges();
  await f.whenStable();
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  return { f, el, api, board, approved, set: (t: TicketDto) => { current = t; }, flush: async () => { f.detectChanges(); await f.whenStable(); f.detectChanges(); } };
}

const type = (el: HTMLElement, text: string) => {
  const ta = el.querySelector('textarea') as HTMLTextAreaElement;
  ta.value = text;
  ta.dispatchEvent(new Event('input'));
  return ta;
};
const enter = (ta: HTMLElement) => ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));

describe('ticketTitle', () => {
  it('uses the first line', () => expect(ticketTitle('add commands\nmore text')).toBe('add commands'));
  it('cuts long text at 60 chars on a word boundary', () => {
    const t = ticketTitle('add commands to the workspaces so it can run web, api, all the different commands to run stuff');
    expect(t.length).toBeLessThanOrEqual(60);
    expect(t).toBe('add commands to the workspaces so it can run web, api, all');
  });
  it('hard-cuts a single long word', () => expect(ticketTitle('x'.repeat(80))).toBe('x'.repeat(60)));
});

describe('PlanDialogComponent', () => {
  it('enter_creates_ticket_and_opens_planner', async () => {
    const { f, el, api, board } = await setup({ planAgent: null });
    const thought = 'add commands to the workspaces so it can run web, api, all the different commands to run stuff in the background';
    enter(type(el, thought));
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'add commands to the workspaces so it can run web, api, all', thought, '', [], true, 'task', undefined, true);
    await f.whenStable();
    expect(api.ticketPlanOpen).toHaveBeenCalledTimes(1);
    expect(api.ticketPlanOpen).toHaveBeenCalledWith('w1', 7);
    expect(board.draft('w1').planTicket).toBe(7);
  });

  it('start sends the draft screenshots and clears them', async () => {
    const { f, el, api, board } = await setup({ planAgent: null });
    board.patchDraft('w1', { screenshots: ['/a.png'] });
    f.detectChanges();
    enter(type(el, 'add a button'));
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'add a button', 'add a button', '', ['/a.png'], true, 'task', undefined, true);
    await f.whenStable();
    expect(board.draft('w1').screenshots).toEqual([]);
    expect(board.draft('w1').planTicket).toBe(7);
  });

  it('start asks for naming', async () => {
    const { f, el, api } = await setup({ planAgent: null });
    enter(type(el, 'add a button'));
    await f.whenStable();
    expect((api.ticketCreate.mock.calls[0] as unknown[])[8]).toBe(true);
  });

  it('Open in tab clears the open ticket and emits its id', async () => {
    const { f, el, board } = await setup({ planTicket: 7 });
    const opened = vi.fn();
    f.componentInstance.openTab.subscribe(opened);
    (el.querySelector('button[aria-label="Open in tab"]') as HTMLButtonElement).click();
    expect(opened).toHaveBeenCalledWith(7);
    expect(board.draft('w1').planTicket).toBeNull();
  });

  it('header reads Planning T-7 while naming, then the title with T-7 muted', async () => {
    const naming = await setup({ planTicket: 7, t: ticket({ naming: true, title: 'First line' }) });
    expect(naming.el.querySelector('.ttl')!.textContent!.trim()).toBe('Planning T-7');
    expect(naming.el.querySelector('.t-title')!.textContent).toBe('Naming…');
    expect(naming.el.textContent).not.toContain('First line');
  });

  it('header reads Planning {title} with T-7 once named', async () => {
    const { el } = await setup({ planTicket: 7, t: ticket({ naming: false, title: 'Project commands' }) });
    expect(el.querySelector('.ttl .nm')!.textContent).toBe('Planning Project commands');
    expect(el.querySelector('.ttl .id')!.textContent).toBe('T-7');
    expect(el.querySelector('.t-title')!.textContent).toBe('Project commands');
  });

  it('drops a ticket that was started elsewhere', async () => {
    const { board } = await setup({ planTicket: 7, t: ticket({ state: 'in_progress' }) });
    expect(board.draft('w1').planTicket).toBeNull();
  });

  it('drops a ticket that was approved elsewhere', async () => {
    const { board } = await setup({ planTicket: 7, t: ticket({ planApprovedMs: 5 }) });
    expect(board.draft('w1').planTicket).toBeNull();
  });

  it('keeps a ticket that is still being planned', async () => {
    const { board } = await setup({ planTicket: 7 });
    expect(board.draft('w1').planTicket).toBe(7);
  });

  it('focuses the text box on open', async () => {
    const { el } = await setup();
    expect(document.activeElement).toBe(el.querySelector('textarea'));
  });

  it('shift+enter does not submit', async () => {
    const { el, api } = await setup();
    const ta = type(el, 'hi');
    ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true, cancelable: true }));
    expect(api.ticketCreate).not.toHaveBeenCalled();
  });

  it('write_it_myself_shows_manual_form', async () => {
    const { el, board } = await setup();
    const rows = [...el.querySelectorAll('.row')] as HTMLElement[];
    expect(rows.map((r) => r.textContent?.replace(/\s+/g, ' ').trim())).toEqual(['Plan it with Claude↵', '≡Write it myself⌘E']);
    expect(rows[0].querySelector('hmx-claude-mark svg')).toBeTruthy();
    rows[1].click();
    expect(board.draft('w1').mode).toBe('manual');
  });

  it('remembers_last_mode', async () => {
    const { board } = await setup({ mode: 'manual' });
    board.patchDraft('w1', { title: 'x' });
    board.clearDraft('w1');
    expect(board.draft('w1').mode).toBe('manual');
    expect(JSON.parse(localStorage.getItem('hmux.boardDraft.w1')!).mode).toBe('manual');
  });

  it('approve_disabled_until_steps', async () => {
    const { el } = await setup({ planTicket: 7, t: ticket({ planStage: 'design', design: 'd' }) });
    const btn = el.querySelector('.approve') as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    expect(el.querySelector('.note')?.textContent).toContain("Approve unlocks once there's a plan");
  });

  it('approve_calls_api_and_closes', async () => {
    const { f, el, api, board, approved } = await setup({ planTicket: 7, t: ticket({ planStage: 'plan', design: 'd', plan: [step(1), step(2)] }) });
    expect(el.textContent).toContain('Plan · 2 steps');
    expect(el.textContent).toContain('✓ agreed');
    expect(el.querySelector('.note')?.textContent).toContain('Starts T-7 with a fresh agent that follows these steps only');
    (el.querySelector('.approve') as HTMLButtonElement).click();
    await f.whenStable();
    expect(api.ticketPlanApprove).toHaveBeenCalledWith('w1', 7);
    expect(approved).toHaveBeenCalledWith(7);
    expect(board.draft('w1').planTicket).toBeNull();
  });

  it('shows a queue message instead of closing', async () => {
    const { f, el, approved } = await setup({ planTicket: 7, approve: 'Waiting for a free slot', t: ticket({ planStage: 'plan', design: 'd', plan: [step(1)] }) });
    (el.querySelector('.approve') as HTMLButtonElement).click();
    await f.whenStable();
    f.detectChanges();
    expect(approved).not.toHaveBeenCalled();
    expect(el.querySelector('.note')?.textContent).toContain('Waiting for a free slot');
  });

  it('reopens_open_planning_ticket', async () => {
    const { el, api } = await setup({ planTicket: 7, t: ticket({ title: 'Project commands' }) });
    expect(api.ticketDetail).toHaveBeenCalledWith('w1', 7);
    expect(el.querySelector('textarea')).toBeNull();
    expect(el.querySelector('hmx-chat-pane')).not.toBeNull();
    expect(el.querySelector('.t-title')?.textContent).toContain('Project commands');
    expect(el.querySelector('.ttl')?.textContent).toContain('Planning Project commands');
  });

  it('stage_strip_follows_plan_stage', async () => {
    const { el } = await setup({ planTicket: 7, t: ticket({ planStage: 'design' }) });
    const spans = [...el.querySelectorAll('.stages span')].map((s) => `${s.textContent}:${s.className}`);
    expect(spans).toEqual(['Talk:done', 'Design:now', 'Plan:', 'Approve:']);
  });

  it('drops a planTicket that no longer exists', async () => {
    localStorage.clear();
    const api = { ticketDetail: vi.fn(async () => { throw 'no such ticket'; }), onBoardChanged: vi.fn(async () => () => {}) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    TestBed.overrideComponent(PlanDialogComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
    const board = TestBed.inject(BoardService);
    board.patchDraft('w1', { planTicket: 9 });
    const f = TestBed.createComponent(PlanDialogComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.detectChanges();
    await f.whenStable();
    expect(board.draft('w1').planTicket).toBeNull();
  });

  it('keeps the planning chat on a transient ticketDetail error', async () => {
    localStorage.clear();
    const api = { ticketDetail: vi.fn(async () => { throw 'network down'; }), onBoardChanged: vi.fn(async () => () => {}) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    TestBed.overrideComponent(PlanDialogComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
    const board = TestBed.inject(BoardService);
    board.patchDraft('w1', { planTicket: 9 });
    const f = TestBed.createComponent(PlanDialogComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.detectChanges();
    await f.whenStable();
    expect(board.draft('w1').planTicket).toBe(9);
  });

  it('keeps the typed thought in the draft until Enter', async () => {
    const { el, board } = await setup();
    type(el, 'half a thought');
    expect(board.draft('w1').description).toBe('half a thought');
  });

  it('renders the design as markdown', async () => {
    const { el } = await setup({ planTicket: 7, t: ticket({ planStage: 'design', design: 'Commands in `.hmux/commands.json`.' }) });
    expect(el.querySelector('.sec .md code')?.textContent).toBe('.hmux/commands.json');
    expect(el.textContent).not.toContain('`');
  });

  describe('Approve while the planner works', () => {
    const planned = async (status: string) => {
      const r = await setup({ planTicket: 7, t: ticket({ planStage: 'approve', design: 'd', plan: [step(1)] }) });
      TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w1', agents: [{ id: 'pl1', name: 'Plan T-7', status, kind: 'acp', planOf: 'T-7' }] }] as never);
      await r.flush();
      return r;
    };
    const approveBtn = (el: HTMLElement) => el.querySelector('.approve') as HTMLButtonElement;

    it('is disabled, with a note, and ⌘↵ does nothing while the planner is running', async () => {
      const { f, el, api } = await planned('running');
      expect(approveBtn(el).disabled).toBe(true);
      expect(el.querySelector('.foot .note')?.textContent).toContain('Claude is still working on the plan');
      el.querySelector('.side')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }));
      await f.whenStable();
      expect(api.ticketPlanApprove).not.toHaveBeenCalled();
    });

    it('is enabled while the planner is idle', async () => {
      const { el } = await planned('idle');
      expect(approveBtn(el).disabled).toBe(false);
    });
  });

  describe('keys from the chat composer', () => {
    const planned = () => setup({ planTicket: 7, t: ticket({ planStage: 'plan', design: 'd', plan: [step(1)] }) });
    const composer = (el: HTMLElement) => {
      const ta = document.createElement('textarea');
      el.querySelector('hmx-chat-pane')!.appendChild(ta);
      return ta;
    };
    const press = (target: HTMLElement, init: KeyboardEventInit, prevent = false) => {
      const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      if (prevent) target.addEventListener('keydown', (x) => x.preventDefault(), { once: true });
      target.dispatchEvent(e);
    };

    it('⌘↵ in the composer does not approve', async () => {
      const { f, el, api } = await planned();
      press(composer(el), { key: 'Enter', metaKey: true });
      await f.whenStable();
      expect(api.ticketPlanApprove).not.toHaveBeenCalled();
    });

    it('⌘↵ outside the composer approves', async () => {
      const { f, el, api } = await planned();
      press(el.querySelector('.side') as HTMLElement, { key: 'Enter', metaKey: true });
      await f.whenStable();
      expect(api.ticketPlanApprove).toHaveBeenCalledWith('w1', 7);
    });

    it('an Esc the chat handled does not close the dialog', async () => {
      const { el, f } = await planned();
      const closed = vi.fn();
      f.componentInstance.closed.subscribe(closed);
      press(composer(el), { key: 'Escape' }, true);
      expect(closed).not.toHaveBeenCalled();
      press(composer(el), { key: 'Escape' });
      expect(closed).toHaveBeenCalledTimes(1);
    });
  });

  it('headings read T-<n> · <title> from the epic sub-tasks', async () => {
    const epic = ticket({ id: 5, kind: 'epic', planStage: 'plan', design: 'd', subtaskIds: [6], plan: [{ ...step(1), sub: 6 }] });
    localStorage.clear();
    const api = {
      ticketDetail: vi.fn(async () => ({ ticket: epic, run: null, checks: [], events: [], planAgent: 'pl1' })),
      boardState: vi.fn(async () => ({ tickets: [epic, ticket({ id: 6, title: 'Runner', parentId: 5 })] })),
      onBoardChanged: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async () => 'data:image/png;base64,'),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    TestBed.overrideComponent(PlanDialogComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
    TestBed.inject(BoardService).patchDraft('w1', { planTicket: 5 });
    const f = TestBed.createComponent(PlanDialogComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    for (let i = 0; i < 3; i++) { f.detectChanges(); await f.whenStable(); }
    expect((f.nativeElement as HTMLElement).querySelector('.hmx-plan-sub')?.textContent).toBe('T-6 · Runner');
  });
});
