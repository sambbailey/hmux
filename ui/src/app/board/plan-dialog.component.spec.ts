import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, PlanStepDto, TicketDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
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

async function setup(opts: { t?: TicketDto; planTicket?: number | null; mode?: 'plan' | 'manual'; approve?: string | null } = {}) {
  localStorage.clear();
  let current = opts.t ?? ticket();
  const api = {
    ticketCreate: vi.fn(async () => current),
    ticketPlanOpen: vi.fn(async () => 'pl1'),
    ticketPlanApprove: vi.fn(async () => opts.approve ?? null),
    ticketDetail: vi.fn(async () => ({ ticket: current, run: null, checks: [], events: [], planAgent: 'pl1' })),
    onBoardChanged: vi.fn(async () => () => {}),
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
    const { f, el, api, board } = await setup();
    const thought = 'add commands to the workspaces so it can run web, api, all the different commands to run stuff in the background';
    enter(type(el, thought));
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'add commands to the workspaces so it can run web, api, all', thought, '', [], false, 'task');
    expect(api.ticketPlanOpen).toHaveBeenCalledWith('w1', 7);
    expect(board.draft('w1').planTicket).toBe(7);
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
    expect(rows.map((r) => r.textContent?.replace(/\s+/g, ' ').trim())).toEqual(['✻Plan it with Claude↵', '≡Write it myself⌘E']);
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
    expect(el.querySelector('.ttl')?.textContent).toContain('Planning T-7');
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
});
