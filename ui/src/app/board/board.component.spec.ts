import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardChangedEvent, BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { BoardComponent, ticketOrder } from './board.component';

function ticket(id: number, state: TicketState, over: Partial<TicketDto> = {}): TicketDto {
  return {
    id, title: `Ticket ${id}`, description: '', acceptance: '', state, subStatus: null, position: id,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null,
    behindBase: false, createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null,
    checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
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
    boardGitInit: vi.fn(async () => {}),
    confirmAction: vi.fn(async () => true),
    onBoardChanged: vi.fn(async (cb: (e: BoardChangedEvent) => void) => {
      changed = cb;
      return () => {};
    }),
    onFileDrop: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async (p: string) => `data:image/png;base64,${btoa(p)}`),
    pickImages: vi.fn(async () => [] as string[]),
    savePastedImage: vi.fn(async () => '/data/pasted/pasted-1.png'),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const notes: string[] = [];
  const mount = async (ws = 'w1') => {
    const fixture = TestBed.createComponent(BoardComponent);
    fixture.componentRef.setInput('workspaceId', ws);
    fixture.componentRef.setInput('workspaceName', 'Proj');
    fixture.componentInstance.notify.subscribe((m: string) => notes.push(m));
    document.body.appendChild(fixture.nativeElement);
    fixture.detectChanges();
    await fixture.whenStable();
    fixture.detectChanges();
    return fixture;
  };
  const fixture = await mount();
  const el = fixture.nativeElement as HTMLElement;
  /** Close the board and open it again (as switching to an agent tab and back does). */
  const reopen = async (ws = 'w1') => {
    fixture.destroy();
    el.remove();
    const f = await mount(ws);
    return { fixture: f, el: f.nativeElement as HTMLElement };
  };
  return { fixture, el, api, notes, reopen, fire: (e: BoardChangedEvent) => changed(e) };
}

describe('BoardComponent', () => {
  beforeEach(() => localStorage.clear());
  it('renders columns from config names', async () => {
    const { el } = await setup(board([], { columns: ['Todo', 'Doing', 'Check', 'Shipped'] }));
    const titles = [...el.querySelectorAll('.col-title .t')].map((n) => n.textContent?.trim());
    expect(titles).toEqual(['Todo', 'Doing', 'Check', 'Shipped']);
  });

  it('shows a loading state until the first board load resolves', async () => {
    let resolve!: (b: BoardDto) => void;
    const { fixture, el } = await setup(board([]), { boardState: vi.fn(() => new Promise<BoardDto>((r) => (resolve = r))) });
    expect(el.querySelector('.loading')?.textContent).toContain('Setting up board');
    expect(el.querySelector('.cols')).toBeNull();
    resolve(board([]));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(el.querySelector('.loading')).toBeNull();
    expect(el.querySelector('.cols')).not.toBeNull();
  });

  it('loading state clears when the first load fails', async () => {
    const { el, notes } = await setup(board([]), { boardState: vi.fn(async () => { throw new Error('boom'); }) });
    expect(el.querySelector('.loading')).toBeNull();
    expect(notes).toContain('boom');
  });

  it('header shows the project, how many are running, and has no settings toggle or close button', async () => {
    const { el } = await setup(board([], { running: 1, maxConcurrent: 3 }));
    expect(el.querySelector('.head .name')!.textContent!.trim()).toBe('Proj');
    expect(el.querySelector('.head .count')!.textContent!.trim()).toBe('1 of 3 running');
    expect(el.querySelector('.settings-btn')).toBeNull();
    expect(el.querySelector('.close')).toBeNull();
    expect(el.querySelector('hmx-board-settings')).toBeNull();
    expect(el.querySelector('.cols')).toBeTruthy();
  });

  it('card timer follows its agent status change, not the ticket update time', async () => {
    const now = Date.now();
    const { fixture, el } = await setup(board([ticket(4, 'in_progress', { agentId: 'a1', updatedMs: now - 116_000 })]));
    expect(el.querySelector('hmx-ticket-card .time')?.textContent).toBe('1:56');
    fixture.componentRef.setInput('agentSince', { a1: now - 440_000 });
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-card .time')?.textContent).toBe('7:20');
  });

  it('header has no Board settings button (reach it from Settings)', async () => {
    const { el } = await setup(board([]));
    const labels = [...el.querySelectorAll<HTMLButtonElement>('.head button')].map((b) => b.textContent!.trim());
    expect(labels).not.toContain('Board settings');
    expect(labels).toContain('New ticket');
  });

  it('a ticket modal floats over the board and leaves the columns where they are', async () => {
    const { fixture, el } = await setup(board([ticket(1, 'in_progress')]), { ticketGet: vi.fn(async () => ({})), ticketEvents: vi.fn(async () => []) });
    (el.querySelector('hmx-ticket-card') as HTMLElement).click();
    fixture.detectChanges();
    const drawer = el.querySelector('hmx-ticket-drawer') as HTMLElement;
    expect(drawer.parentElement).toBe(el.querySelector('.modal-backdrop'));
    expect(el.querySelector('.work')!.parentElement).toBe(el.querySelector('.page'));
    expect(el.querySelector('.page > hmx-ticket-drawer')).toBeNull();
  });

  it('ticketOrder lists ids column by column, in each column\'s order', () => {
    expect(ticketOrder([[ticket(3, 'backlog')], [ticket(1, 'in_progress'), ticket(7, 'blocked')], [ticket(5, 'review')], []])).toEqual([3, 1, 7, 5]);
  });

  it('quick look: arrow keys step to the next and previous ticket in board order, clamped at the ends', async () => {
    const { fixture, el } = await setup(board([ticket(1, 'backlog'), ticket(2, 'in_progress')]));
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    const key = (k: string) => {
      el.querySelector('hmx-ticket-drawer')!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
      fixture.detectChanges();
    };
    expect(el.querySelector('hmx-ticket-drawer')?.getAttribute('aria-label')).toBe('Ticket T-1');
    expect(el.querySelector('hmx-ticket-drawer')?.textContent).toContain('1 of 2');
    key('ArrowLeft');
    expect(el.querySelector('hmx-ticket-drawer')?.getAttribute('aria-label')).toBe('Ticket T-1');
    key('ArrowRight');
    expect(el.querySelector('hmx-ticket-drawer')?.getAttribute('aria-label')).toBe('Ticket T-2');
    expect(el.querySelector('hmx-ticket-drawer')?.textContent).toContain('2 of 2');
  });

  it('quick look: Open in tab emits openTicketTab and closes the modal; the hint row names the keys', async () => {
    const { fixture, el } = await setup(board([ticket(1, 'backlog')]));
    const tabs: number[] = [];
    fixture.componentInstance.openTicketTab.subscribe((id: number) => tabs.push(id));
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.modal-backdrop .hints')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('↑↓ choose · ↵ do it · ← → prev / next · ⌘↵ open in tab · Esc close');
    el.querySelector('hmx-ticket-drawer')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true }));
    fixture.detectChanges();
    expect(tabs).toEqual([1]);
    expect(el.querySelector('hmx-ticket-drawer')).toBeNull();
  });

  it('quick look: stepping to another ticket starts it fresh, without the last ticket\'s typed answer', async () => {
    const ask = { blockedKind: 'ask', blockedDetail: 'Which?' };
    const { fixture, el } = await setup(board([ticket(5, 'blocked', ask), ticket(6, 'blocked', ask)]), { ticketDetail: vi.fn(async () => ({ ticket: ticket(5, 'blocked'), run: null, checks: [], events: [] })), acpState: vi.fn(async () => ({ type: 'running' })) });
    (el.querySelector('hmx-ticket-card[data-id="5"]') as HTMLElement).click();
    fixture.detectChanges();
    const ta = el.querySelector('textarea.answer') as HTMLTextAreaElement;
    ta.value = 'for T-5 only';
    ta.dispatchEvent(new Event('input'));
    fixture.detectChanges();
    el.querySelector('hmx-ticket-drawer')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')?.getAttribute('aria-label')).toBe('Ticket T-6');
    expect((el.querySelector('textarea.answer') as HTMLTextAreaElement).value).toBe('');
  });

  it('blocked card shows needs-you in progress column', async () => {
    const { el } = await setup(board([ticket(1, 'blocked', { blockedKind: 'question' }), ticket(2, 'in_progress')]));
    const cols = el.querySelectorAll('.col');
    const card = cols[1].querySelector('hmx-ticket-card[data-id="1"]');
    expect(card).toBeTruthy();
    expect(card!.querySelector('.dot')!.getAttribute('data-status')).toBe('needs_you');
    expect(card!.textContent).toContain('Needs you');
    expect(cols[1].querySelector('hmx-ticket-card[data-id="2"] .dot')!.getAttribute('data-status')).toBe('running');
  });

  const type = (input: HTMLInputElement | HTMLTextAreaElement, v: string) => {
    input.value = v;
    input.dispatchEvent(new Event('input'));
  };

  it('plus_opens_new_ticket_box', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'backlog')]));
    let asked = 0;
    fixture.componentInstance.newTicket.subscribe(() => asked++);
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    (el.querySelector('.col .add-btn') as HTMLButtonElement).click();
    expect(asked).toBe(2);
  });




  it('board icons are sized up and the + follows the text scale', async () => {
    const { el, fixture } = await setup(board([]));
    const size = (sel: string) => {
      const svg = el.querySelector(`${sel} svg`)!;
      return [svg.getAttribute('width'), svg.getAttribute('height')];
    };
    const add = el.querySelector('.add-btn') as HTMLButtonElement;
    expect(getComputedStyle(add).width).toBe('24px');
    document.documentElement.style.setProperty('--text-scale', '2');
    try {
      expect(getComputedStyle(add).fontSize).toBe('32px');
    } finally {
      document.documentElement.style.removeProperty('--text-scale');
    }
  });

  it('open drawer restored on reopen', async () => {
    const extra = {
      ticketDetail: vi.fn(async () => ({ ticket: ticket(1, 'in_progress'), run: null, checks: [], events: [] })),
      ticketChanges: vi.fn(async () => []),
    };
    const { el, fixture, reopen } = await setup(board([ticket(1, 'in_progress')]), extra);
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    const r = await reopen();
    r.fixture.detectChanges();
    expect(r.el.querySelector('hmx-ticket-drawer')).toBeTruthy();
  });











  /** Pointer helpers: elementFromPoint is mocked so a point maps to the element a test names. */
  function ptr(type: string, target: EventTarget, x = 0, y = 0): void {
    target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y }));
  }
  function pointAt(el: Element | null): void {
    (document as unknown as { elementFromPoint: unknown }).elementFromPoint = vi.fn(() => el);
  }
  /** Press the card, move past the threshold, release over `over`. */
  function dragCard(card: Element, over: Element): void {
    ptr('pointerdown', card, 10, 10);
    pointAt(over);
    ptr('pointermove', card, 40, 40);
    ptr('pointerup', card, 40, 40);
  }

  it('a backend refusal snaps back and toasts its reason', async () => {
    const { el, fixture, api, notes } = await setup(
      board([ticket(1, 'backlog'), ticket(2, 'review')], {}),
      { ticketMove: vi.fn(async () => Promise.reject('T-2 cannot move from review to backlog')) },
    );
    const card = el.querySelector('hmx-ticket-card[data-id="2"]') as HTMLElement;
    const doneCol = el.querySelectorAll('.col')[0] as HTMLElement;
    dragCard(card, doneCol);
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketMove).toHaveBeenCalledWith('w1', 2, 'backlog');
    expect(notes).toEqual(['T-2 cannot move from review to backlog']);
    expect(el.querySelectorAll('.col')[2].querySelector('hmx-ticket-card[data-id="2"]')).toBeTruthy();
    expect(doneCol.querySelector('hmx-ticket-card[data-id="2"]')).toBeNull();
  });

  it('illegal drop snaps back and toasts', async () => {
    const { el, fixture, api, notes } = await setup(board([ticket(1, 'done')]));
    dragCard(el.querySelector('hmx-ticket-card[data-id="1"]')!, el.querySelectorAll('.col')[2]);
    await fixture.whenStable();
    fixture.detectChanges();
    expect(notes).toEqual(["Can't move a ticket from Done to Review"]);
    expect(api.ticketMove).not.toHaveBeenCalled();
    expect(api.ticketStart).not.toHaveBeenCalled();
    expect(el.querySelectorAll('.col')[3].querySelector('hmx-ticket-card[data-id="1"]')).toBeTruthy();
  });

  async function dragTo(el: HTMLElement, fixture: { whenStable(): Promise<unknown> }, id: number, col: number) {
    dragCard(el.querySelector(`hmx-ticket-card[data-id="${id}"]`)!, el.querySelectorAll('.col')[col]);
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
  }

  it('drag backlog to in progress starts the ticket', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog')]));
    await dragTo(el, fixture, 1, 1);
    expect(api.ticketStart).toHaveBeenCalledWith('w1', 1);
    expect(api.ticketMove).not.toHaveBeenCalled();
  });

  it('review to done approves, any to backlog resets, others make no backend call', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog'), ticket(2, 'review'), ticket(3, 'in_progress')]));
    await dragTo(el, fixture, 2, 3);
    expect(api.ticketMove).toHaveBeenLastCalledWith('w1', 2, 'done');
    await dragTo(el, fixture, 3, 0);
    expect(api.ticketMove).toHaveBeenLastCalledWith('w1', 3, 'backlog');
    api.ticketMove.mockClear();
    await dragTo(el, fixture, 1, 3); // backlog -> done
    await dragTo(el, fixture, 1, 2); // backlog -> review
    await dragTo(el, fixture, 3, 2); // in progress -> review
    await dragTo(el, fixture, 2, 1); // review -> in progress
    expect(api.ticketMove).not.toHaveBeenCalled();
    expect(api.ticketStart).not.toHaveBeenCalled();
  });

  it('drag to done and drag to backlog ask first; declining changes nothing', async () => {
    const confirmAction = vi.fn(async (_message: string, _okLabel: string) => false);
    const { el, fixture, api, notes } = await setup(board([ticket(2, 'review'), ticket(3, 'in_progress')]), { confirmAction });
    await dragTo(el, fixture, 2, 3);
    expect(confirmAction).toHaveBeenCalledTimes(1);
    expect(confirmAction.mock.calls[0][0]).toContain('T-2');
    expect(confirmAction.mock.calls[0][0]).toContain('merge');
    await dragTo(el, fixture, 3, 0);
    expect(confirmAction).toHaveBeenCalledTimes(2);
    expect(confirmAction.mock.calls[1][0]).toContain('T-3');
    expect(confirmAction.mock.calls[1][0]).toContain('delete');
    expect(api.ticketMove).not.toHaveBeenCalled();
    expect(notes).toEqual([]);
    confirmAction.mockResolvedValue(true);
    await dragTo(el, fixture, 3, 0);
    expect(api.ticketMove).toHaveBeenCalledWith('w1', 3, 'backlog');
  });

  it('starting a ticket and reordering never ask', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog'), ticket(2, 'backlog')]));
    await dragTo(el, fixture, 1, 1);
    expect(api.ticketStart).toHaveBeenCalled();
    expect(api.confirmAction).not.toHaveBeenCalled();
  });

  it('toasts a merge error that newly appears on a review ticket', async () => {
    const { fixture, api, notes, fire } = await setup(board([ticket(2, 'review')]));
    api.boardState.mockResolvedValue(board([ticket(2, 'review', { lastError: 'commit or stash in /r first' })]));
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    expect(notes).toEqual(['T-2 merge failed: commit or stash in /r first']);
    // The same error on the next refresh is not toasted again.
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    expect(notes.length).toBe(1);
  });


  it('a failed board-changed refetch toasts instead of rejecting', async () => {
    const { fixture, api, notes, fire } = await setup(board([]));
    api.boardState.mockRejectedValueOnce('db locked');
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    expect(notes).toEqual(['db locked']);
  });

  it('moves focus into the board on open', async () => {
    const { el } = await setup(board([]));
    expect(el.contains(document.activeElement)).toBe(true);
  });



  it('reorders within backlog', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog'), ticket(2, 'backlog'), ticket(3, 'backlog')]));
    const first = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    const last = el.querySelector('hmx-ticket-card[data-id="3"]') as HTMLElement;
    dragCard(first, last);
    await fixture.whenStable();
    expect(api.ticketReorder).toHaveBeenCalledWith('w1', [2, 3, 1]);
  });

  it('pressing a card does not start a text selection', async () => {
    const { el } = await setup(board([ticket(1, 'backlog')]));
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    const down = new MouseEvent('pointerdown', { bubbles: true, cancelable: true, button: 0, clientX: 10, clientY: 10 });
    card.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    ptr('pointerup', card, 10, 10);
  });

  it('click without movement opens the card', async () => {
    const { el, fixture, api } = await setup(board([ticket(1, 'backlog')]));
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    ptr('pointerdown', card, 10, 10);
    ptr('pointermove', card, 12, 11);
    ptr('pointerup', card, 12, 11);
    card.click();
    await fixture.whenStable();
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')).toBeTruthy();
    expect(el.querySelector('.drag-ghost')).toBeNull();
    expect(api.ticketStart).not.toHaveBeenCalled();
    expect(api.ticketReorder).not.toHaveBeenCalled();
  });

  it('a drag shows a ghost and highlights the column, and does not open the card', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'backlog')]));
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    ptr('pointerdown', card, 10, 10);
    pointAt(el.querySelectorAll('.col')[1]);
    ptr('pointermove', card, 40, 40);
    fixture.detectChanges();
    expect(el.querySelector('.drag-ghost')).toBeTruthy();
    expect(el.querySelectorAll('.col')[1].classList).toContain('over');
    ptr('pointerup', card, 40, 40);
    card.click();
    fixture.detectChanges();
    expect(el.querySelector('.drag-ghost')).toBeNull();
    expect(el.querySelector('hmx-ticket-drawer, hmx-review-drawer')).toBeNull();
  });

  it('esc during drag cancels', async () => {
    const { el, fixture, api, notes } = await setup(board([ticket(1, 'backlog')]));
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    ptr('pointerdown', card, 10, 10);
    pointAt(el.querySelectorAll('.col')[1]);
    ptr('pointermove', card, 40, 40);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    ptr('pointerup', card, 40, 40);
    await fixture.whenStable();
    fixture.detectChanges();
    expect(el.querySelector('.drag-ghost')).toBeNull();
    expect(api.ticketStart).not.toHaveBeenCalled();
    expect(notes).toEqual([]);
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

  it('clicking a card opens the ticket drawer; a review card opens the review drawer', async () => {
    const extra = {
      ticketDetail: vi.fn(async () => ({ ticket: ticket(1, 'in_progress'), run: null, checks: [], events: [] })),
      ticketChanges: vi.fn(async () => []),
    };
    const { el, fixture } = await setup(board([ticket(1, 'in_progress'), ticket(2, 'review')]), extra);
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')).toBeTruthy();
    expect(el.querySelector('hmx-review-drawer')).toBeNull();
    (el.querySelector('hmx-ticket-card[data-id="2"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')).toBeNull();
    expect(el.querySelector('hmx-review-drawer')).toBeTruthy();
  });

  it('the open ticket or review renders inside a modal backdrop', async () => {
    const extra = {
      ticketDetail: vi.fn(async () => ({ ticket: ticket(1, 'in_progress'), run: null, checks: [], events: [] })),
      ticketChanges: vi.fn(async () => []),
    };
    const { el, fixture } = await setup(board([ticket(1, 'in_progress'), ticket(2, 'review')]), extra);
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.modal-backdrop hmx-ticket-drawer')).toBeTruthy();
    (el.querySelector('hmx-ticket-card[data-id="2"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.modal-backdrop hmx-review-drawer')).toBeTruthy();
  });

  it('a pointerdown on the backdrop closes the modal; one inside it does not', async () => {
    const extra = {
      ticketDetail: vi.fn(async () => ({ ticket: ticket(1, 'in_progress'), run: null, checks: [], events: [] })),
      ticketChanges: vi.fn(async () => []),
    };
    const { el, fixture } = await setup(board([ticket(1, 'in_progress')]), extra);
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    const drawer = el.querySelector('hmx-ticket-drawer') as HTMLElement;
    drawer.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')).toBeTruthy();
    (el.querySelector('.modal-backdrop') as HTMLElement).dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer')).toBeNull();
  });

  it('open tab from a drawer is re-emitted', async () => {
    const extra = {
      ticketDetail: vi.fn(async () => ({ ticket: ticket(1, 'in_progress'), run: null, checks: [], events: [] })),
    };
    const { el, fixture } = await setup(board([ticket(1, 'in_progress', { agentId: 'a9' })]), extra);
    const opened: string[] = [];
    fixture.componentInstance.openTab.subscribe((id: string) => opened.push(id));
    (el.querySelector('hmx-ticket-card') as HTMLElement).click();
    fixture.detectChanges();
    ([...el.querySelectorAll('hmx-ticket-drawer button')].find((b) => b.textContent?.trim() === 'Open tab') as HTMLElement).click();
    expect(opened).toEqual(['a9']);
  });

  describe('git init', () => {
    const initBtn = (el: HTMLElement) =>
      [...el.querySelectorAll<HTMLButtonElement>('.empty button')].find((b) => b.textContent!.trim() === 'Initialise git repo');

    it('non-git empty state offers init', async () => {
      const { el } = await setup(board([], { isGit: false }));
      expect(initBtn(el)).toBeTruthy();
    });

    it('init confirms then calls api and refreshes', async () => {
      const confirmAction = vi.fn(async (_m: string, _ok: string) => true);
      const { el, fixture, api } = await setup(board([], { isGit: false }), { confirmAction });
      const calls = api.boardState.mock.calls.length;
      initBtn(el)!.click();
      await fixture.whenStable();
      expect(confirmAction.mock.calls[0][0]).toBe(
        'Create a git repo here and commit the current files as the first commit? Files matched by .gitignore are skipped.',
      );
      expect(api.boardGitInit).toHaveBeenCalledWith('w1');
      expect(api.boardState.mock.calls.length).toBeGreaterThan(calls);
    });

    it('declining the confirm does nothing', async () => {
      const { el, fixture, api } = await setup(board([], { isGit: false }), { confirmAction: vi.fn(async () => false) });
      initBtn(el)!.click();
      await fixture.whenStable();
      expect(api.boardGitInit).not.toHaveBeenCalled();
    });

    it('init error shown inline', async () => {
      const { el, fixture } = await setup(board([], { isGit: false }), {
        boardGitInit: vi.fn(async () => {
          throw 'Author identity unknown';
        }),
      });
      initBtn(el)!.click();
      await fixture.whenStable();
      fixture.detectChanges();
      expect(el.querySelector('.empty .err')!.textContent).toContain('Author identity unknown');
      expect(initBtn(el)!.disabled).toBe(false);
    });
  });

  describe('done column', () => {
    const doneTickets = (n: number) => Array.from({ length: n }, (_, k) => ticket(k + 1, 'done', { updatedMs: k }));
    const doneIds = (el: HTMLElement) => [...el.querySelectorAll('.col:nth-child(4) hmx-ticket-card')].map((c) => c.getAttribute('data-id'));
    const moreBtn = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('.more-btn');
    const archiveBtn = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('.archive-btn');

    it('lists the 10 most recent, newest first, with Show more', async () => {
      const { el, fixture } = await setup(board(doneTickets(12)));
      expect(doneIds(el)).toEqual(['12', '11', '10', '9', '8', '7', '6', '5', '4', '3']);
      expect(el.querySelector('.col:nth-child(4) .n')!.textContent).toBe('12');
      expect(moreBtn(el)!.textContent).toContain('2');
      moreBtn(el)!.click();
      fixture.detectChanges();
      expect(doneIds(el).length).toBe(12);
      expect(moreBtn(el)).toBeNull();
    });

    it('no Show more at 10 or fewer', async () => {
      const { el } = await setup(board(doneTickets(10)));
      expect(moreBtn(el)).toBeNull();
    });

    it('archive button only when something is done', async () => {
      const { el } = await setup(board([ticket(1, 'backlog')]));
      expect(archiveBtn(el)).toBeNull();
    });

    it('archives all done after confirm', async () => {
      const ticketArchiveDone = vi.fn(async () => 3);
      const confirmAction = vi.fn(async (_m: string, _l: string) => true);
      const { el, fixture } = await setup(board(doneTickets(3)), { ticketArchiveDone, confirmAction });
      archiveBtn(el)!.click();
      await fixture.whenStable();
      expect(confirmAction.mock.calls[0][0]).toContain('Archive 3 done tickets');
      expect(ticketArchiveDone).toHaveBeenCalledWith('w1');
    });

    it('declining the confirm archives nothing', async () => {
      const ticketArchiveDone = vi.fn(async () => 0);
      const { el, fixture } = await setup(board(doneTickets(2)), { ticketArchiveDone, confirmAction: vi.fn(async () => false) });
      archiveBtn(el)!.click();
      await fixture.whenStable();
      expect(ticketArchiveDone).not.toHaveBeenCalled();
    });
  });

  describe('epics', () => {
    const tree = () => [
      ticket(90, 'in_progress', { kind: 'epic', subtaskIds: [91, 92], subtasksMerged: 1 }),
      ticket(91, 'done', { parentId: 90, subtaskIndex: 1 }),
      ticket(92, 'in_progress', { parentId: 90, subtaskIndex: 2 }),
      ticket(5, 'backlog'),
    ];
    const ids = (el: HTMLElement) => [...el.querySelectorAll('hmx-ticket-card')].map((c) => c.getAttribute('data-id'));

    it('hides sub-tasks unless toggled', async () => {
      const { fixture, el } = await setup(board(tree()));
      expect(ids(el).sort()).toEqual(['5', '90']);
      const toggle = el.querySelector<HTMLInputElement>('.show-sub input')!;
      expect(toggle).toBeTruthy();
      toggle.click();
      fixture.detectChanges();
      expect(ids(el).sort()).toEqual(['5', '90', '91', '92']);
      expect(localStorage.getItem('hmux.board.showSubtasks')).toBe('1');
    });

    it('expands a compact sub-task list on the epic card', async () => {
      const { fixture, el } = await setup(board(tree()));
      expect(el.querySelector('.sub-list')).toBeNull();
      el.querySelector<HTMLButtonElement>('.sub-toggle')!.click();
      fixture.detectChanges();
      const rows = [...el.querySelectorAll('.sub-list .sub-row')].map((r) => [...r.children].map((c) => c.textContent?.trim()).filter(Boolean).join(' '));
      expect(rows).toEqual(['T-90.1 Ticket 91', 'T-90.2 Ticket 92']);
    });
  });
});
