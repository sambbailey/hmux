import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, PlanStepDto, TicketDto } from '../api.service';
import { ChatPaneComponent } from '../chat-pane.component';
import { BacklogPageComponent } from './backlog-page.component';
import { TicketTabsService } from './ticket-tabs.service';

@Component({ selector: 'hmx-chat-pane', template: '' })
class StubChat {
  agent = input.required<AgentDto>();
  active = input(true);
  embedded = input(false);
  placeholder = input<string | null>(null);
}

const step = (n: number): PlanStepDto => ({ n, title: `Step ${n}`, files: ['a.rs'], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '' }) as PlanStepDto;
function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 7, title: 'Fix it', description: '', acceptance: '', state: 'backlog', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null, checksFailing: false, retries: 0,
    design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}

async function setup(opts: { t?: TicketDto; planAgent?: string | null; wantsPlan?: boolean; planOpen?: () => Promise<string>; approve?: string | null } = {}) {
  const t = opts.t ?? ticket();
  let boardChanged: ((e: { workspaceId: string }) => void) | null = null;
  const api = {
    ticketDetail: vi.fn(async () => ({ ticket: t, run: null, checks: [], events: [], planAgent: opts.planAgent ?? null })),
    ticketPlanOpen: vi.fn(opts.planOpen ?? (async () => 'pl1')),
    ticketPlanApprove: vi.fn(async () => opts.approve ?? null),
    ticketStart: vi.fn(async () => null),
    ticketUpdate: vi.fn(async () => undefined),
    ticketReady: vi.fn(async () => undefined),
    ticketDelete: vi.fn(async () => undefined),
    boardState: vi.fn(async () => ({ tickets: [t] })),
    onBoardChanged: vi.fn(async (cb: (e: { workspaceId: string }) => void) => { boardChanged = cb; return () => {}; }),
    imagePreview: vi.fn(async () => ''),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  TestBed.overrideComponent(BacklogPageComponent, { remove: { imports: [ChatPaneComponent] }, add: { imports: [StubChat] } });
  if (opts.wantsPlan) TestBed.inject(TicketTabsService).open('w1', t.id, { plan: true });
  const f = TestBed.createComponent(BacklogPageComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticket', t);
  const flush = async () => { f.detectChanges(); await f.whenStable(); await new Promise((r) => setTimeout(r)); f.detectChanges(); };
  await flush();
  return { f, el: f.nativeElement as HTMLElement, api, flush, fireBoard: () => boardChanged?.({ workspaceId: 'w1' }) };
}

describe('BacklogPageComponent', () => {
  beforeEach(() => localStorage.clear());

  it('no_planner_renders_solo_doc', async () => {
    const { el } = await setup();
    expect(el.querySelector('.split')).toBeNull();
    expect(el.querySelector('hmx-ticket-doc')?.getAttribute('data-mode')).toBe('solo');
  });

  it('requested_plan_shows_split_before_planner_exists', async () => {
    const { el } = await setup({ wantsPlan: true, planOpen: () => new Promise<string>(() => {}) });
    expect(el.querySelector('.split')).toBeTruthy();
    expect(el.querySelector('hmx-ticket-doc')?.getAttribute('data-mode')).toBe('plan');
  });

  it('opens_planner_once_even_with_board_events_in_flight', async () => {
    let resolve!: (v: string) => void;
    const { api, fireBoard, flush } = await setup({ wantsPlan: true, planOpen: () => new Promise<string>((r) => (resolve = r)) });
    fireBoard();
    fireBoard();
    await flush();
    resolve('pl1');
    await flush();
    fireBoard();
    await flush();
    expect(api.ticketPlanOpen).toHaveBeenCalledTimes(1);
  });

  it('existing planner shows the chat split', async () => {
    const { el } = await setup({ planAgent: 'pl1' });
    expect(el.querySelector('.split hmx-chat-pane')).toBeTruthy();
  });

  it('approve_queued_message_shows_and_keeps_tab', async () => {
    const { el, api, flush } = await setup({ planAgent: 'pl1', t: ticket({ plan: [step(1)], planStage: 'plan' }), approve: 'Waiting for a free slot' });
    [...el.querySelectorAll('button')].find((b) => b.textContent?.includes('Approve and start'))!.click();
    await flush();
    expect(api.ticketPlanApprove).toHaveBeenCalledWith('w1', 7);
    expect(el.textContent).toContain('Waiting for a free slot');
  });

  it('Plan with Claude opens the planner and the split', async () => {
    const { el, api, flush } = await setup();
    [...el.querySelectorAll('button')].find((b) => b.textContent?.includes('Plan with Claude'))!.click();
    await flush();
    expect(api.ticketPlanOpen).toHaveBeenCalledWith('w1', 7);
    expect(el.querySelector('.split')).toBeTruthy();
  });

  it('solo edit saves through ticketUpdate', async () => {
    const { el, api, f } = await setup();
    el.querySelector<HTMLElement>('hmx-ticket-doc p.text')!.click();
    f.detectChanges();
    const ta = el.querySelector<HTMLTextAreaElement>('textarea.body')!;
    ta.value = 'New title';
    ta.dispatchEvent(new Event('input'));
    ta.dispatchEvent(new Event('blur'));
    expect(api.ticketUpdate).toHaveBeenCalledWith('w1', 7, { description: 'New title' });
  });

  it('plan_bar_shows_draft_state_and_stage', async () => {
    const { el } = await setup({ planAgent: 'pl1', t: ticket({ planStage: 'design', naming: true }) });
    const bar = el.querySelector('hmx-ticket-bar')!;
    expect(bar.querySelector('.tt.ph')?.textContent?.trim()).toBe('Naming…');
    expect(bar.querySelector('.st')?.textContent).toContain('Draft');
    expect(bar.querySelector('.dots')?.textContent).toContain('Design');
    expect(bar.querySelectorAll('.dots i.on, .dots i.done').length).toBe(2);
    expect(el.querySelector('hmx-ticket-doc .meta, hmx-ticket-doc .ttl')).toBeNull();
  });

  it('solo_bar_has_plan_and_delete_and_renames', async () => {
    const { el, api, f } = await setup();
    const acts = [...el.querySelectorAll('hmx-ticket-bar .acts button')].map((b) => b.textContent?.trim());
    expect(acts).toEqual(['Delete', 'Plan with Claude']);
    expect(el.querySelector('hmx-ticket-bar .st')?.textContent).toContain('Backlog');
    el.querySelector<HTMLElement>('hmx-ticket-bar .tt')!.click();
    f.detectChanges();
    const input = el.querySelector<HTMLInputElement>('hmx-ticket-bar input.tt')!;
    input.value = 'Renamed';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    expect(api.ticketUpdate).toHaveBeenCalledWith('w1', 7, { title: 'Renamed' });
  });

  it('proposed_solo_offers_mark_ready_and_reads_draft', async () => {
    const { el } = await setup({ t: ticket({ proposed: true }) });
    const acts = [...el.querySelectorAll('hmx-ticket-bar .acts button')].map((b) => b.textContent?.trim());
    expect(acts).toContain('Mark ready');
    expect(el.querySelector('hmx-ticket-bar .st')?.textContent).toContain('Draft');
  });
});
