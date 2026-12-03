import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardChangedEvent, BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { BoardComponent } from './board.component';

function ticket(id: number, state: TicketState, over: Partial<TicketDto> = {}): TicketDto {
  return {
    id, title: `Ticket ${id}`, description: '', acceptance: '', state, subStatus: null, position: id,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null,
    behindBase: false, createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null,
    checksFailing: false, retries: 0, ...over,
  };
}

function board(tickets: TicketDto[], over: Partial<BoardDto> = {}): BoardDto {
  return { isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets, running: 0, maxConcurrent: 2, ...over };
}

async function setup(b: BoardDto, over: Record<string, unknown> = {}) {
  let changed: (e: BoardChangedEvent) => void = () => {};
  const api = {
    boardState: vi.fn(async () => b),
    ticketCreate: vi.fn(async () => ticket(9, 'backlog')),
    ticketReorder: vi.fn(async () => {}),
    ticketMove: vi.fn(async () => {}),
    ticketStart: vi.fn(async () => {}),
    onBoardChanged: vi.fn(async (cb: (e: BoardChangedEvent) => void) => {
      changed = cb;
      return () => {};
    }),
    onFileDrop: vi.fn(async () => () => {}),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const fixture = TestBed.createComponent(BoardComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  const notes: string[] = [];
  fixture.componentInstance.notify.subscribe((m: string) => notes.push(m));
  fixture.detectChanges();
  await fixture.whenStable();
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  return { fixture, el, api, notes, fire: (e: BoardChangedEvent) => changed(e) };
}

describe('BoardComponent', () => {
  it('renders columns from config names', async () => {
    const { el } = await setup(board([], { columns: ['Todo', 'Doing', 'Check', 'Shipped'] }));
    const titles = [...el.querySelectorAll('.col-title')].map((n) => n.textContent?.trim());
    expect(titles).toEqual(['Todo', 'Doing', 'Check', 'Shipped']);
  });

  it('blocked card shows needs-you in progress column', async () => {
    const { el } = await setup(board([ticket(1, 'blocked', { blockedKind: 'question' }), ticket(2, 'in_progress')]));
    const cols = el.querySelectorAll('.col');
    const card = cols[1].querySelector('hmx-ticket-card[data-id="1"]');
    expect(card).toBeTruthy();
    expect(card!.querySelector('.dot')!.getAttribute('data-status')).toBe('needs_you');
    expect(card!.textContent).toContain('needs you');
    expect(cols[1].querySelector('hmx-ticket-card[data-id="2"] .dot')!.getAttribute('data-status')).toBe('running');
  });

  it('create form requires title', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    const submit = el.querySelector('.new-form .create') as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    const title = el.querySelector('.new-form input') as HTMLInputElement;
    title.value = '  Add login  ';
    title.dispatchEvent(new Event('input'));
    fixture.detectChanges();
    expect(submit.disabled).toBe(false);
    submit.click();
    await fixture.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Add login', '', '');
  });

  it('illegal drop snaps back and toasts', async () => {
    const { el, fixture, api, notes } = await setup(
      board([ticket(1, 'backlog'), ticket(2, 'review')], {}),
      { ticketMove: vi.fn(async () => Promise.reject('T-1 cannot move from backlog to done')) },
    );
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    const doneCol = el.querySelectorAll('.col')[3] as HTMLElement;
    card.dispatchEvent(new Event('dragstart', { bubbles: true }));
    doneCol.dispatchEvent(new Event('drop', { bubbles: true, cancelable: true }));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketMove).toHaveBeenCalledWith('w1', 1, 'done');
    expect(notes).toEqual(['T-1 cannot move from backlog to done']);
    expect(el.querySelectorAll('.col')[0].querySelector('hmx-ticket-card[data-id="1"]')).toBeTruthy();
    expect(doneCol.querySelector('hmx-ticket-card')).toBeNull();
  });

  it('reorders within backlog', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog'), ticket(2, 'backlog'), ticket(3, 'backlog')]));
    const first = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    const last = el.querySelector('hmx-ticket-card[data-id="3"]') as HTMLElement;
    first.dispatchEvent(new Event('dragstart', { bubbles: true }));
    last.dispatchEvent(new Event('drop', { bubbles: true, cancelable: true }));
    await fixture.whenStable();
    expect(api.ticketReorder).toHaveBeenCalledWith('w1', [2, 3, 1]);
  });

  it('non-git shows empty state', async () => {
    const { el } = await setup(board([], { isGit: false }));
    expect(el.textContent).toContain('This project needs a git repo for the board');
    expect(el.querySelector('.col')).toBeNull();
  });

  it('refetches on board-changed', async () => {
    const { el, fixture, api, fire } = await setup(board([]));
    expect(api.boardState).toHaveBeenCalledTimes(1);
    api.boardState.mockResolvedValueOnce(board([ticket(5, 'backlog')]));
    fire({ workspaceId: 'other' });
    await fixture.whenStable();
    expect(api.boardState).toHaveBeenCalledTimes(1);
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.boardState).toHaveBeenCalledTimes(2);
    expect(el.querySelector('hmx-ticket-card[data-id="5"]')).toBeTruthy();
  });
});
