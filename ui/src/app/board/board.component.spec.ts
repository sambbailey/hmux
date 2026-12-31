import { SchedulesService } from './schedules.service';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardChangedEvent, BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { BoardComponent } from './board.component';
import { trigger, triggers } from './schedules.testing';
import { signal } from '@angular/core';
import { FarBoardService, FarTwin } from './far-board.service';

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

const noRemote = () => ({ twin: signal(null), board: signal(null), unbrought: signal(() => false), refetch: async () => {} });

async function setup(b: BoardDto, over: Record<string, unknown> = {}, providers: unknown[] = []) {
  const listeners: ((e: BoardChangedEvent) => void)[] = [];
  const api = {
    triggerList: vi.fn(async () => triggers()),
    boardState: vi.fn(async () => b),
    ticketStops: vi.fn(async () => [] as unknown[]),
    ticketProofChecks: vi.fn(async () => [] as unknown[]),
    boardConfigGet: vi.fn(async () => ({ effective: {} as Record<string, unknown>, overridden: [] })),
    ticketCreate: vi.fn(async () => ticket(9, 'backlog')),
    ticketReorder: vi.fn(async () => {}),
    ticketMove: vi.fn(async () => {}),
    ticketStart: vi.fn(async () => {}),
    boardGitInit: vi.fn(async () => {}),
    confirmAction: vi.fn(async () => true),
    onBoardChanged: vi.fn(async (cb: (e: BoardChangedEvent) => void) => {
      listeners.push(cb);
      return () => {};
    }),
    onFileDrop: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async (p: string) => `data:image/png;base64,${btoa(p)}`),
    pickImages: vi.fn(async () => [] as string[]),
    savePastedImage: vi.fn(async () => '/data/pasted/pasted-1.png'),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, { provide: FarBoardService, useValue: noRemote() }, ...(providers as [])] });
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
  return { fixture, el, api, notes, reopen, fire: (e: BoardChangedEvent) => listeners.forEach((cb) => cb(e)) };
}

describe('BoardComponent', () => {
  beforeEach(() => localStorage.clear());
  it('a card names a hidden sub-task it waits for by the label the server sends', async () => {
    localStorage.clear();
    const { el } = await setup(board([
      ticket(1, 'in_progress', { kind: 'epic', subtaskIds: [2] }),
      ticket(2, 'in_progress', { parentId: 1, subtaskIndex: 1 }),
      ticket(3, 'backlog', { startsAfter: 2, waiting: true, waitsFor: [{ label: 'T-1.1', ticketId: 2, status: 'In progress', done: false, problem: null }] }),
    ]));
    expect(el.querySelector('hmx-ticket-card[data-id="3"] .line')?.textContent).toBe('After T-1.1');
  });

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

  it('without Claude it asks for it in place of New ticket; the tickets still open', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'backlog')]));
    fixture.componentRef.setInput('claude', false);
    fixture.detectChanges();
    expect(el.querySelector('.new-btn')).toBeNull();
    expect(el.querySelector('.col .add-btn')).toBeNull();
    const needs = el.querySelector('.head hmx-needs-claude')!;
    expect(needs.textContent).toContain('Tickets run on Claude.');
    let adds = 0;
    const opened: number[] = [];
    fixture.componentInstance.addClaude.subscribe(() => adds++);
    fixture.componentInstance.openTicketTab.subscribe((o) => opened.push(o.id));
    needs.querySelector('button')!.click();
    expect(adds).toBe(1);
    el.querySelector<HTMLElement>('hmx-ticket-card[data-id="1"]')!.click();
    fixture.detectChanges();
    expect(opened.length + el.querySelectorAll('hmx-ticket-drawer').length).toBeGreaterThan(0);
  });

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

  it('names a sub-task T-<epic>.<n> in the merge-failed and queued toasts and the confirms', async () => {
    const sub = (over: Partial<TicketDto> = {}) => board([
      ticket(1, 'in_progress', { kind: 'epic', subtaskIds: [7] }),
      ticket(7, 'review', { parentId: 1, subtaskIndex: 2, ...over }),
    ]);
    const { fixture, api, notes, fire } = await setup(sub());
    const c = fixture.componentInstance as any;
    api.ticketStart.mockResolvedValue('Queued behind T-3' as never);
    await c.dropAction({ ws: 'w1', t: ticket(7, 'backlog', { parentId: 1, subtaskIndex: 2 }) }, 'in_progress')();
    await c.dropAction({ ws: 'w1', t: sub().tickets[1] }, 'done')();
    expect(api.confirmAction.mock.calls.at(-1)).toContain('Approve T-1.2 and merge it into the base branch?');
    expect(notes).toEqual(['T-1.2: Queued behind T-3']);
    await c.dropAction({ ws: 'w1', t: sub().tickets[1] }, 'backlog')();
    expect((api.confirmAction.mock.calls.at(-1) as unknown[]).join(' ')).toContain('Reset T-1.2 to Backlog?');
    api.boardState.mockResolvedValue(sub({ lastError: 'boom' }));
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    expect(notes.at(-1)).toBe('T-1.2 merge failed: boom');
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
    const opened: number[] = [];
    fixture.componentInstance.openTicketTab.subscribe((o) => opened.push(o.id));
    const card = el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement;
    ptr('pointerdown', card, 10, 10);
    ptr('pointermove', card, 12, 11);
    ptr('pointerup', card, 12, 11);
    card.click();
    await fixture.whenStable();
    fixture.detectChanges();
    expect(opened).toEqual([1]);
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
    expect(el.textContent).toContain('This workspace needs a git repo for the board');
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

  it('card_click_emits_openTicketTab', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'backlog'), ticket(2, 'review')]));
    const opened: number[] = [];
    fixture.componentInstance.openTicketTab.subscribe((o) => opened.push(o.id));
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    (el.querySelector('hmx-ticket-card[data-id="2"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(opened).toEqual([1, 2]);
  });

  it('board_renders_no_drawer', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'in_progress')]));
    (el.querySelector('hmx-ticket-card[data-id="1"]') as HTMLElement).click();
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-drawer, hmx-review-drawer, .modal-backdrop')).toBeNull();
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

describe('BoardComponent schedules', () => {
  beforeEach(() => localStorage.clear());
  const button = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('.sched');
  const menu = (el: HTMLElement) => el.querySelector('hmx-schedules-menu');
  const stuck = trigger(1, { last: { ticketId: 9, label: 'T-9', result: 'needs_you', ms: 0, reason: null } });

  it('a button left of New ticket opens and closes the list', async () => {
    const { fixture, el } = await setup(board([]));
    expect(button(el)!.textContent!.trim()).toBe('Schedules');
    expect(button(el)!.compareDocumentPosition(el.querySelector('.new-btn')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(button(el)!.getAttribute('aria-expanded')).toBe('false');
    button(el)!.click();
    fixture.detectChanges();
    expect(menu(el)).not.toBeNull();
    expect(button(el)!.getAttribute('aria-expanded')).toBe('true');
    button(el)!.click();
    fixture.detectChanges();
    expect(menu(el)).toBeNull();
  });

  it.each([
    ['Esc', () => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))],
    ['an outside click', () => document.body.click()],
  ])('%s closes the list and focuses the button', async (_name, act) => {
    const { fixture, el } = await setup(board([]));
    button(el)!.click();
    fixture.detectChanges();
    await fixture.whenStable();
    act();
    fixture.detectChanges();
    expect(menu(el)).toBeNull();
    expect(document.activeElement).toBe(button(el));
  });

  it('leaves focus with what an outside click opened', async () => {
    const { fixture, el } = await setup(board([]));
    const field = document.body.appendChild(document.createElement('input'));
    fixture.componentInstance.newTicket.subscribe(() => field.focus());
    button(el)!.click();
    fixture.detectChanges();
    await fixture.whenStable();
    el.querySelector<HTMLButtonElement>('.new-btn')!.click();
    fixture.detectChanges();
    expect(menu(el)).toBeNull();
    expect(document.activeElement).toBe(field);
    field.remove();
  });

  async function openList(over: Record<string, unknown> = {}) {
    const all = await setup(board([]), over);
    button(all.el)!.click();
    all.fixture.detectChanges();
    await all.fixture.whenStable();
    return all;
  }

  it('leaves the list open on an Esc something above it already took', async () => {
    const { fixture, el } = await openList();
    const esc = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    esc.preventDefault();
    document.dispatchEvent(esc);
    fixture.detectChanges();
    expect(menu(el)).not.toBeNull();
  });

  it('keeps the button and the open list when a refetch fails', async () => {
    const list = vi.fn(async () => triggers());
    const { fixture, el, fire } = await openList({ triggerList: list });
    list.mockRejectedValueOnce('gone');
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    fixture.detectChanges();
    expect(button(el)).not.toBeNull();
    expect(menu(el)).not.toBeNull();
  });

  it('closes the list for good when there is no data to show', async () => {
    const { fixture, el, fire } = await openList({ triggerList: vi.fn(async () => triggers()) });
    TestBed.inject(SchedulesService).data.set(null);
    fixture.detectChanges();
    expect(button(el)).toBeNull();
    fire({ workspaceId: 'w1' });
    await fixture.whenStable();
    fixture.detectChanges();
    expect(button(el)).not.toBeNull();
    expect(menu(el)).toBeNull();
  });

  it('leaves focus on a focusable control the outside click landed on', async () => {
    const { fixture, el } = await openList();
    const field = document.body.appendChild(document.createElement('input'));
    field.focus();
    field.click();
    fixture.detectChanges();
    expect(menu(el)).toBeNull();
    expect(document.activeElement).toBe(field);
    field.remove();
  });

  it('a click on empty board space still returns focus to the button', async () => {
    const { fixture, el } = await openList();
    el.querySelector<HTMLElement>('.cols')!.click();
    fixture.detectChanges();
    expect(document.activeElement).toBe(button(el));
  });

  it('refetches when the list opens, not when it closes', async () => {
    const { fixture, el, api } = await openList();
    expect(api.triggerList).toHaveBeenCalledTimes(2);
    button(el)!.click();
    fixture.detectChanges();
    expect(api.triggerList).toHaveBeenCalledTimes(2);
  });

  it.each([
    ['a row', '.row .main', 'Edit schedule'],
    ['the footer', '.foot', 'Add schedule'],
  ])('%s opens the form over the board, and closing it returns focus to the button', async (_name, sel, title) => {
    const { fixture, el } = await openList({ triggerList: vi.fn(async () => triggers([trigger(1)])), triggerPreview: vi.fn(async () => 0) });
    el.querySelector<HTMLButtonElement>(`hmx-schedules-menu ${sel}`)!.click();
    fixture.detectChanges();
    await fixture.whenStable();
    expect(menu(el)).toBeNull();
    expect(el.querySelector('hmx-schedule-dialog h2')!.textContent).toBe(title);
    expect(el.classList).toContain('modal');
    [...el.querySelectorAll<HTMLButtonElement>('hmx-schedule-dialog button')].find((b) => b.textContent!.trim() === 'Cancel')!.click();
    fixture.detectChanges();
    expect(el.querySelector('hmx-schedule-dialog')).toBeNull();
    expect(el.classList).not.toContain('modal');
    expect(document.activeElement).toBe(button(el));
  });

  it('turns amber when a schedule is stuck', async () => {
    const { el } = await setup(board([]), { triggerList: vi.fn(async () => triggers([stuck])) });
    expect(button(el)!.classList).toContain('stuck');
  });

  it('is plain otherwise', async () => {
    const { el } = await setup(board([]), { triggerList: vi.fn(async () => triggers([trigger(1)])) });
    expect(button(el)!.classList).not.toContain('stuck');
  });

  it('has no button, and says nothing, when the list fails', async () => {
    const { el, notes } = await setup(board([]), { triggerList: vi.fn(async () => { throw 'unknown method'; }) });
    expect(button(el)).toBeNull();
    expect(notes).toEqual([]);
  });

  it('has no button without a git repo', async () => {
    const { el } = await setup(board([], { isGit: false }));
    expect(button(el)).toBeNull();
  });

  it('refetches when this board changes', async () => {
    const { api, fire } = await setup(board([]));
    fire({ workspaceId: 'w1' });
    expect(api.triggerList).toHaveBeenCalledTimes(2);
  });
});

describe('BoardComponent stops', () => {
  it('switches between the board and the stops, counting the open ones', async () => {
    const open = {
      id: 1, projectId: 'w1', ticketId: 4, title: 'Stuck', deleted: false, runId: 1, kind: 'question', level: 10,
      reason: 'which way?', tries: 1, agentId: null, chatMark: null, openedMs: Date.now(), closedMs: null, endedBy: null, outcome: null,
    };
    const { fixture, el, api } = await setup(board([ticket(4, 'blocked')]), { ticketStops: vi.fn(async () => [open]) });
    await new Promise((r) => setTimeout(r));
    fixture.detectChanges();
    const seg = [...el.querySelectorAll<HTMLButtonElement>('.view-seg button')];
    expect(seg.map((b) => b.textContent!.trim())).toEqual(['Board', 'Stops · 1']);
    seg[1].click();
    fixture.detectChanges();
    expect(el.querySelector('.cols')).toBeNull();
    expect(el.querySelector('hmx-stops-view')!.textContent).toContain('which way?');
    expect(api.ticketStops).toHaveBeenCalledWith('w1');
    seg[0].click();
    fixture.detectChanges();
    expect(el.querySelector('.cols')).not.toBeNull();
  });

  it('offers To check while Proof is on or something is waiting, with the number', async () => {
    const labels = (el: HTMLElement) => [...el.querySelectorAll<HTMLButtonElement>('.view-seg button')].map((b) => b.textContent!.trim());
    const views = async (over: Record<string, unknown>) => {
      TestBed.resetTestingModule();
      const s = await setup(board([ticket(4, 'done')]), over);
      await new Promise((r) => setTimeout(r));
      s.fixture.detectChanges();
      return s;
    };
    expect(labels((await views({})).el)).toEqual(['Board', 'Stops']);
    const on = vi.fn(async () => ({ effective: { proof_enabled: true }, overridden: [] }));
    expect(labels((await views({ boardConfigGet: on })).el)).toEqual(['Board', 'Stops', 'To check']);
    const one = { proofId: 1, index: 0, ticketId: 4, title: 'x', text: 'Feels smooth', result: 'needs_you', saw: 's', endedMs: 0, deleted: false };
    const { el, fixture } = await views({ ticketProofChecks: vi.fn(async () => [one]) });
    expect(labels(el)).toEqual(['Board', 'Stops', 'To check · 1']);
    el.querySelectorAll<HTMLButtonElement>('.view-seg button')[2].click();
    fixture.detectChanges();
    expect(el.querySelector('.cols')).toBeNull();
    expect(el.querySelector('hmx-proof-checks-view')!.textContent).toContain('Feels smooth');
  });
});

describe('BoardComponent of a linked pair', () => {
  beforeEach(() => localStorage.clear());

  async function pair(here: TicketDto[], there: TicketDto[], offline = false, over: Record<string, unknown> = {}) {
    const far = {
      twin: signal<FarTwin | null>({ ws: 'r1', home: 'w1', name: 'devbox', offline }),
      board: signal<BoardDto | null>(board(there, { running: 1 })),
      unbrought: signal((t: TicketDto) => t.state === 'done'),
      refetch: vi.fn(async () => {}),
    };
    const s = await setup(board(here, { running: 1 }), { ticketArchiveDone: vi.fn(async () => {}), ...over }, [{ provide: FarBoardService, useValue: far }]);
    const at = (key: string) => s.el.querySelector<HTMLElement>(`hmx-ticket-card[data-key="${key}"]`)!;
    const keys = (col: number) => [...s.el.querySelectorAll('.col')[col].querySelectorAll('hmx-ticket-card')].map((c) => c.getAttribute('data-key'));
    const drag = async (from: Element, to: Element) => {
      document.elementFromPoint = () => to as Element;
      from.dispatchEvent(new MouseEvent('pointerdown', { button: 0, bubbles: true }));
      window.dispatchEvent(new MouseEvent('pointermove', { clientX: 50, clientY: 50 }));
      window.dispatchEvent(new MouseEvent('pointerup', { clientX: 50, clientY: 50 }));
      await s.fixture.whenStable();
    };
    const opened: { workspaceId: string; id: number }[] = [];
    s.fixture.componentInstance.openTicketTab.subscribe((o) => opened.push(o));
    return { ...s, far, at, keys, drag, opened };
  }

  const stop = (projectId: string, reason: string) => ({
    id: 1, projectId, ticketId: 4, title: 'Stuck', deleted: false, runId: 1, kind: 'question', level: 10,
    reason, tries: 1, agentId: null, chatMark: null, openedMs: Date.now(), closedMs: null, endedBy: null, outcome: null,
  });
  const settle = async (f: any) => {
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  const both = {
    ticketStops: vi.fn(async (ws: string) => [stop(ws, ws === 'w1' ? 'mine?' : 'theirs?')]),
    ticketProofChecks: vi.fn(async (ws: string) => [{ proofId: 1, index: 0, ticketId: 4, title: 'x', text: `check of ${ws}`, result: 'needs_you', saw: 's', endedMs: 0, deleted: false }]),
  };
  const seg = (el: HTMLElement) => [...el.querySelectorAll<HTMLButtonElement>('.view-seg button')];
  const heads = (el: HTMLElement) => [...el.querySelectorAll('.lists h2')].map((h) => h.textContent!.trim());

  it('Stops and To check count both machines, one list under each name', async () => {
    const { el, fixture, opened } = await pair([ticket(4, 'blocked')], [ticket(4, 'blocked')], false, both);
    await settle(fixture);
    expect(seg(el).map((b) => b.textContent!.trim())).toEqual(['Board', 'Stops · 2', 'To check · 2']);
    seg(el)[1].click();
    fixture.detectChanges();
    expect(heads(el)).toEqual(['This Mac', 'devbox']);
    expect([...el.querySelectorAll('hmx-stops-view')].map((v) => v.textContent!.includes('theirs?'))).toEqual([false, true]);
    seg(el)[2].click();
    fixture.detectChanges();
    expect(heads(el)).toEqual(['This Mac', 'devbox']);
    el.querySelectorAll('hmx-proof-checks-view')[1].querySelector<HTMLButtonElement>('.hmx-gbtn')!.click();
    expect(opened).toEqual([{ workspaceId: 'r1', id: 4 }]);
  });

  it('leaves the remote’s lists out while it is away', async () => {
    const { el, fixture } = await pair([ticket(4, 'blocked')], [], true, both);
    await settle(fixture);
    expect(seg(el)[1].textContent!.trim()).toBe('Stops · 1');
    seg(el)[1].click();
    fixture.detectChanges();
    expect(heads(el)).toEqual(['This Mac']);
  });

  it('the schedules list switches machine, and the form gets that workspace', async () => {
    const list = vi.fn(async (_ws: string) => triggers());
    const { el, fixture, far } = await pair([], [], false, { triggerList: list, triggerPreview: vi.fn(async () => null) });
    await settle(fixture);
    el.querySelector<HTMLButtonElement>('.sched')!.click();
    fixture.detectChanges();
    const machines = () => [...el.querySelectorAll<HTMLButtonElement>('hmx-schedules-menu .hmx-seg button')];
    expect(machines().map((b) => [b.textContent!.trim(), b.getAttribute('aria-pressed')])).toEqual([['This Mac', 'true'], ['devbox', 'false']]);
    machines()[1].click();
    fixture.detectChanges();
    await settle(fixture);
    expect(list.mock.calls.at(-1)).toEqual(['r1']);
    expect(machines()[1].getAttribute('aria-pressed')).toBe('true');
    far.twin.set({ ...far.twin()!, offline: true });
    fixture.detectChanges();
    await settle(fixture);
    expect(list.mock.calls.at(-1)).toEqual(['w1']);
    far.twin.set({ ...far.twin()!, offline: false });
    fixture.detectChanges();
    expect(machines()[0].getAttribute('aria-pressed')).toBe('true');
    machines()[1].click();
    fixture.detectChanges();
    await settle(fixture);
    el.querySelector<HTMLButtonElement>('hmx-schedules-menu .foot')!.click();
    fixture.detectChanges();
    const dialog = fixture.debugElement.query((d) => d.name === 'hmx-schedule-dialog').componentInstance;
    expect(dialog.workspaceId()).toBe('r1');
  });

  it('shows both machines’ tickets, each naming its machine and opening its own', async () => {
    const { at, keys, opened, el } = await pair([ticket(12, 'backlog')], [ticket(12, 'backlog')]);
    expect(keys(0)).toEqual(['w1:12', 'r1:12']);
    expect(at('w1:12').textContent).toContain('This Mac');
    expect(at('r1:12').textContent).toContain('devbox');
    at('w1:12').click();
    at('r1:12').click();
    expect(opened).toEqual([{ workspaceId: 'w1', id: 12 }, { workspaceId: 'r1', id: 12 }]);
    expect(el.querySelector(".head .hmx-seg:not(.view-seg)")).toBeNull();
  });

  it('counts both in the header, only this Mac while the remote is away', async () => {
    const { el, far, fixture } = await pair([], []);
    const count = () => el.querySelector('.head .count')!.textContent!.trim();
    expect(count()).toBe('2 of 4 running');
    far.twin.set({ ...far.twin()!, offline: true });
    fixture.detectChanges();
    expect(count()).toBe('1 of 2 running');
  });

  it('approves a ticket on its own machine', async () => {
    const { at, el, drag, api } = await pair([], [ticket(3, 'review')]);
    await drag(at('r1:3'), el.querySelectorAll('.col')[3]);
    expect(api.ticketMove).toHaveBeenCalledWith('r1', 3, 'done');
  });

  it('reorders only the dragged ticket’s own machine', async () => {
    const { at, drag, api } = await pair([ticket(1, 'backlog'), ticket(2, 'backlog')], [ticket(1, 'backlog'), ticket(2, 'backlog')]);
    await drag(at('r1:2'), at('r1:1'));
    expect(api.ticketReorder).toHaveBeenCalledWith('r1', [2, 1]);
  });

  it('keeps the order when dropped among the other machine’s cards', async () => {
    const { at, drag, api } = await pair([ticket(1, 'backlog'), ticket(2, 'backlog')], [ticket(5, 'backlog')]);
    await drag(at('r1:5'), at('w1:1'));
    expect(api.ticketReorder).not.toHaveBeenCalled();
  });

  it('an away card opens but does not drag', async () => {
    const { at, el, drag, api, opened } = await pair([], [ticket(3, 'review')], true);
    expect(at('r1:3').classList).toContain('away');
    await drag(at('r1:3'), el.querySelectorAll('.col')[3]);
    expect(api.ticketMove).not.toHaveBeenCalled();
    at('r1:3').click();
    expect(opened).toEqual([{ workspaceId: 'r1', id: 3 }]);
  });

  it('Archive all archives both machines, and says how many', async () => {
    const { el, api, fixture } = await pair([ticket(1, 'done')], [ticket(1, 'done')]);
    el.querySelector<HTMLButtonElement>('.archive-btn')!.click();
    await fixture.whenStable();
    expect(api.confirmAction).toHaveBeenCalledWith('Archive 2 done tickets? They are hidden from the board.', 'Archive');
    expect((api as any).ticketArchiveDone.mock.calls).toEqual([['w1'], ['r1']]);
  });

  it('Archive all leaves an away remote alone', async () => {
    const { el, api, fixture } = await pair([ticket(1, 'done')], [ticket(1, 'done')], true);
    el.querySelector<HTMLButtonElement>('.archive-btn')!.click();
    await fixture.whenStable();
    expect(api.confirmAction).toHaveBeenCalledWith('Archive 1 done ticket? They are hidden from the board.', 'Archive');
    expect((api as any).ticketArchiveDone.mock.calls).toEqual([['w1']]);
  });

  it('lists a remote epic’s own sub-tasks', async () => {
    const { el, fixture, opened } = await pair(
      [ticket(2, 'backlog', { title: 'mine' })],
      [ticket(1, 'in_progress', { kind: 'epic', subtaskIds: [2] }), ticket(2, 'in_progress', { parentId: 1, subtaskIndex: 1, title: 'theirs' })],
    );
    el.querySelector<HTMLButtonElement>('.sub-toggle')!.click();
    fixture.detectChanges();
    const row = el.querySelector<HTMLElement>('.sub-row')!;
    expect(row.textContent).toContain('theirs');
    row.click();
    expect(opened).toEqual([{ workspaceId: 'r1', id: 2 }]);
  });
});
