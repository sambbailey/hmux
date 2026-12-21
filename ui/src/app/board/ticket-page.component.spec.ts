import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { TicketPageComponent } from './ticket-page.component';

function ticket(id: number, state: TicketState): TicketDto {
  return {
    id, title: `Ticket ${id}`, description: '', acceptance: '', state, subStatus: null, position: id,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null,
    behindBase: false, createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null,
    checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk',
  };
}

async function setup(tickets: TicketDto[], id: number) {
  const b: BoardDto = { isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets, running: 0, maxConcurrent: 1 };
  const api = {
    boardState: vi.fn(async () => b),
    boardConfigGet: vi.fn(async () => ({ effective: {} })),
    onBoardChanged: vi.fn(async () => () => {}),
    ticketDetail: vi.fn(async () => ({ ticket: tickets[0], run: null, checks: [], events: [] })),
    ticketFiles: vi.fn(async () => []),
    ticketDiff: vi.fn(async () => ''),
    acpState: vi.fn(async () => ({ type: 'running' })),
    imagePreview: vi.fn(async () => ''),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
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
