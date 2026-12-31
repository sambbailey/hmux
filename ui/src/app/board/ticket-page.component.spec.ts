import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { DEFAULT_SETTINGS } from '../settings';
import { BoardService } from './board.service';
import { TicketTabsService } from './ticket-tabs.service';
import { TicketPageComponent } from './ticket-page.component';
import { signal } from '@angular/core';
import { FarBoardService, FarTwin } from './far-board.service';
import { TicketMoveService } from '../link/ticket-move.service';
import { LinkedService } from '../linked.service';
import { WorkspaceStore } from '../workspace-store';

function ticket(id: number, state: TicketState): TicketDto {
  return {
    id, title: `Ticket ${id}`, description: '', acceptance: '', state, subStatus: null, position: id,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null,
    behindBase: false, createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null,
    checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk',
  };
}

const farOf = (t: FarTwin | null, b: BoardDto | null = null) => ({ twin: signal(t), board: signal(b), unbrought: signal(() => false), refetch: async () => {} });

async function setup(tickets: TicketDto[], id: number, far = farOf(null), over: Record<string, unknown> = {}, providers: unknown[] = []) {
  const b: BoardDto = { isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets, running: 0, maxConcurrent: 1 };
  const api = {
    boardState: vi.fn(async () => b),
    boardConfigGet: vi.fn(async () => ({ effective: {} })),
    onBoardChanged: vi.fn(async () => () => {}),
    ticketDetail: vi.fn(async () => ({ ticket: tickets[0], run: null, checks: [], events: [] })),
    ticketFiles: vi.fn(async () => []),
    ticketDiff: vi.fn(async () => ''),
    acpState: vi.fn(async () => ({ type: 'running' })),
    onFileDrop: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async () => ''),
    getSettings: vi.fn(async () => ({ ...DEFAULT_SETTINGS })),
    onSettingsChanged: vi.fn(async () => () => {}),
    onAcpConfigError: vi.fn(async () => () => {}),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, { provide: FarBoardService, useValue: far }, ...(providers as [])] });
  const f = TestBed.createComponent(TicketPageComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticketId', id);
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
  return { f, el: f.nativeElement as HTMLElement, api };
}

describe('TicketPageComponent', () => {
  it('loads the board and shows the ticket full height, without quick look controls', async () => {
    const { el, api } = await setup([ticket(42, 'in_progress')], 42);
    expect(api.boardState).toHaveBeenCalledWith('w1');
    const d = el.querySelector('hmx-ticket-drawer') as HTMLElement;
    expect(d.getAttribute('data-layout')).toBe('page');
    expect(el.querySelector('button[aria-label="Next ticket"]')).toBeNull();
  });

  it('a Review ticket gets the review view', async () => {
    const { el } = await setup([ticket(42, 'review')], 42);
    expect(el.querySelector('hmx-review-drawer')?.getAttribute('data-layout')).toBe('page');
  });

  it('an unapproved Backlog ticket gets the backlog page', async () => {
    const { el } = await setup([ticket(42, 'backlog')], 42);
    expect(el.querySelector('hmx-backlog-page')).toBeTruthy();
    expect(el.querySelector('hmx-ticket-drawer')).toBeNull();
  });

  it('the blank page needs no board', async () => {
    const { el } = await setup([], 0);
    expect(el.querySelector('.st')?.textContent?.trim()).toBe('New ticket');
    expect(el.textContent).not.toContain('no longer on the board');
  });

  it('a ticket just made from the blank page stays, though the board list lacks it', async () => {
    const { f, el } = await setup([], 0);
    const title = el.querySelector('textarea');
    TestBed.inject(TicketTabsService).promote('w1', 42);
    f.componentRef.setInput('ticketId', 42);
    f.detectChanges();
    expect(el.querySelector('textarea')).toBe(title);
    expect(el.textContent).not.toContain('no longer on the board');
  });

  it('once seen, a ticket that goes is gone', async () => {
    const { f, el } = await setup([], 0);
    const board = TestBed.inject(BoardService);
    TestBed.inject(TicketTabsService).promote('w1', 42);
    f.componentRef.setInput('ticketId', 42);
    board.board.set({ ...board.board()!, tickets: [ticket(42, 'backlog')] });
    f.detectChanges();
    expect(el.querySelector('hmx-backlog-page')).not.toBeNull();
    board.board.set({ ...board.board()!, tickets: [] });
    f.detectChanges();
    expect(el.textContent).toContain('T-42 is no longer on the board');
  });

  it('ticket_page_switches_to_drawer_after_approval', async () => {
    const { el } = await setup([{ ...ticket(42, 'backlog'), planApprovedMs: 1 }], 42);
    expect(el.querySelector('hmx-backlog-page')).toBeNull();
    expect(el.querySelector('hmx-ticket-drawer')).toBeTruthy();
  });

  it('says so when the ticket is not on the board', async () => {
    const { el } = await setup([ticket(1, 'backlog')], 42);
    expect(el.textContent).toContain('T-42 is no longer on the board');
  });
});

describe('TicketPageComponent of a linked remote that is away', () => {
  const twin = (offline: boolean): FarTwin => ({ ws: 'w1', home: 'home', name: 'devbox', offline });
  const held = { ...ticket(42, 'backlog'), title: 'Snooze a toast', description: 'For an hour', plan: [] };
  const board: BoardDto = { isGit: true, columns: [], tickets: [held], running: 0, maxConcurrent: 1 };
  const settle = async (f: any) => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };

  it('shows the held ticket to read, asks the remote nothing, and can be closed', async () => {
    const { el, f, api } = await setup([], 42, farOf(twin(true), board));
    expect(el.querySelector('[role="status"]')!.textContent!.trim()).toBe('Can’t reach devbox. You can read this ticket until it is back.');
    expect(el.querySelector<HTMLTextAreaElement>('textarea[aria-label="Title"]')!.value).toBe('Snooze a toast');
    expect(el.querySelector<HTMLTextAreaElement>('textarea[aria-label="Detail"]')!.value).toBe('For an hour');
    expect(el.querySelector('hmx-ticket-fields')!.closest('[inert]')).not.toBeNull();
    expect(api.boardState).not.toHaveBeenCalled();
    expect(api.ticketDetail).not.toHaveBeenCalled();
    let closed = 0;
    f.componentInstance.closed.subscribe(() => closed++);
    el.querySelector<HTMLButtonElement>('button[aria-label="Close ticket"]')!.click();
    expect(closed).toBe(1);
  });

  it('a ticket that was never loaded shows only the line', async () => {
    const { el } = await setup([], 7, farOf(twin(true), board));
    expect(el.querySelector('[role="status"]')).not.toBeNull();
    expect(el.querySelector('hmx-ticket-fields')).toBeNull();
    expect(el.textContent).not.toContain('no longer on the board');
  });

  it('brings the normal page back with the unsaved words', async () => {
    const far = farOf(twin(false), board);
    const { el, f, api } = await setup([held], 42, far, { ticketUpdate: vi.fn(async () => Promise.reject(new Error('offline'))) });
    const title = () => el.querySelector<HTMLTextAreaElement>('textarea[aria-label="Title"]')!;
    title().value = 'Snooze every toast';
    title().dispatchEvent(new Event('input'));
    far.twin.set(twin(true));
    await settle(f);
    expect(el.querySelector('hmx-backlog-page')).toBeNull();
    const loads = api.boardState.mock.calls.length;
    far.twin.set(twin(false));
    await settle(f);
    expect(el.querySelector('hmx-backlog-page')).not.toBeNull();
    expect(title().value).toBe('Snooze every toast');
    expect(api.boardState.mock.calls.length).toBeGreaterThanOrEqual(loads);
  });
});

describe('TicketPageComponent of a ticket cut off on its way out', () => {
  it('reads the hold from the board and offers Keep it here while the remote is away', async () => {
    const held = { ...ticket(42, 'backlog'), moving: { machine: 'devbox', out: true } };
    const moves = { blocked: () => signal('offline'), keep: vi.fn(async () => {}), move: vi.fn() };
    const store = { workspaces: signal([{ id: 'w1', agents: [], link: { remoteName: 'devbox', remoteWorkspaceId: 'r1' } }]), workspaceOf: () => null, agentById: () => null };
    const { el, api } = await setup([held], 42, farOf({ ws: 'r1', home: 'w1', name: 'devbox', offline: true }), { gitStatus: vi.fn(async () => null), ticketPlanOpen: vi.fn() }, [
      { provide: TicketMoveService, useValue: moves },
      { provide: LinkedService, useValue: { homeOf: (id: string) => (id === 'r1' ? 'w1' : id) } },
      { provide: WorkspaceStore, useValue: store },
    ]);
    expect(api.boardState).toHaveBeenCalledWith('w1');
    expect(el.querySelector('hmx-ticket-bar')!.textContent).toContain('Moving to devbox');
    expect(el.querySelector('hmx-runs-on .note')!.textContent).toContain('It finishes when devbox is back.');
    const keep = [...el.querySelectorAll<HTMLButtonElement>('hmx-runs-on .hmx-gbtn')].find((b) => b.textContent!.trim() === 'Keep it here')!;
    keep.click();
    expect(moves.keep).toHaveBeenCalledWith('w1', 42);
  });
});
