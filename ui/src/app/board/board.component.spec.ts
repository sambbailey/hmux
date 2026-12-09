import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardChangedEvent, BoardDto, HmuxApi, TicketDto, TicketState } from '../api.service';
import { BoardComponent, ticketOrder } from './board.component';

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
    expect(el.querySelector('.modal-backdrop .hints')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('Esc close · ← → prev / next · ⌘↵ open in tab');
    (el.querySelector('button[aria-label="Open in tab"]') as HTMLElement).click();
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
    (el.querySelector('button[aria-label="Next ticket"]') as HTMLElement).click();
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

  const draftEl = (el: HTMLElement) => el.querySelector('.col .cards hmx-ticket-draft') as HTMLElement | null;
  const type = (input: HTMLInputElement | HTMLTextAreaElement, v: string) => {
    input.value = v;
    input.dispatchEvent(new Event('input'));
  };

  it('new ticket opens inline draft in backlog', async () => {
    const { el, fixture } = await setup(board([ticket(1, 'backlog')]));
    expect(draftEl(el)).toBeNull();
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    const d = draftEl(el)!;
    expect(d).toBeTruthy();
    expect(el.querySelectorAll('.col')[0].contains(d)).toBe(true);
    expect(d.querySelector('.cards, .draft-full')).toBeNull();
    expect(document.activeElement).toBe(d.querySelector('.d-title'));
    expect((d.querySelector('.d-create') as HTMLButtonElement).disabled).toBe(true);
    // The "+" in the Backlog header opens it too.
    (d.querySelector('.d-cancel') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(draftEl(el)).toBeNull();
    (el.querySelector('.col .add-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(draftEl(el)).toBeTruthy();
  });

  it('Save draft creates a parked ticket', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Idea');
    fixture.detectChanges();
    (el.querySelector('.d-save-draft') as HTMLButtonElement).click();
    await fixture.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Idea', '', '', [], true, 'task');
  });

  it('enter in title creates', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    const title = el.querySelector('.d-title') as HTMLInputElement;
    title.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await fixture.whenStable();
    expect(api.ticketCreate).not.toHaveBeenCalled();
    type(title, '  Add login  ');
    type(el.querySelector('.d-desc') as HTMLTextAreaElement, 'short');
    title.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Add login', 'short', '', [], false, 'task');
    expect(draftEl(el)).toBeNull();
  });

  it('Epic toggle relabels acceptance and creates an epic', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    (el.querySelector('.d-epic') as HTMLInputElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Big');
    type(el.querySelector('.d-acc') as HTMLTextAreaElement, 'all green');
    fixture.detectChanges();
    expect(el.querySelector('.d-acc')?.getAttribute('aria-label')).toBe('Done when (whole epic)');
    (el.querySelector('hmx-ticket-draft .d-create') as HTMLButtonElement).click();
    await fixture.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Big', '', 'all green', [], false, 'epic');
  });

  it('expand keeps draft and collapse restores it', async () => {
    const { el, fixture } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Big idea');
    type(el.querySelector('.d-desc') as HTMLTextAreaElement, 'some notes');
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.draft-full')).toBeTruthy();
    expect((el.querySelector('.d-title') as HTMLInputElement).value).toBe('Big idea');
    expect((el.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('some notes');
    type(el.querySelector('.d-acc') as HTMLTextAreaElement, 'it works');
    (el.querySelector('.collapse') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.draft-full')).toBeNull();
    expect((draftEl(el)!.querySelector('.d-title') as HTMLInputElement).value).toBe('Big idea');
    expect((draftEl(el)!.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('some notes');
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
    add.click();
    fixture.detectChanges();
    expect(size('.expand')).toEqual(['14', '14']);
    expect(size('.shot-add')).toEqual(['14', '14']);
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(size('.collapse')).toEqual(['16', '16']);
  });

  it('draft survives closing and reopening the board', async () => {
    const { el, fixture, reopen } = await setup(board([ticket(1, 'backlog')]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Half written');
    type(el.querySelector('.d-desc') as HTMLTextAreaElement, 'notes');
    const r = await reopen();
    r.fixture.detectChanges();
    const d = draftEl(r.el)!;
    expect(d).toBeTruthy();
    expect((d.querySelector('.d-title') as HTMLInputElement).value).toBe('Half written');
    expect((d.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('notes');
  });

  it('expanded draft reopens expanded', async () => {
    const { el, fixture, reopen } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-acc') as HTMLTextAreaElement, 'done when');
    const r = await reopen();
    r.fixture.detectChanges();
    expect(r.el.querySelector('.draft-full')).toBeTruthy();
    expect((r.el.querySelector('.d-acc') as HTMLTextAreaElement).value).toBe('done when');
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

  it('draft is per workspace', async () => {
    const { el, fixture, reopen } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'For w1');
    const other = await reopen('w2');
    expect(draftEl(other.el)).toBeNull();
    other.fixture.destroy();
    other.el.remove();
    const back = TestBed.createComponent(BoardComponent);
    back.componentRef.setInput('workspaceId', 'w1');
    document.body.appendChild(back.nativeElement);
    back.detectChanges();
    await back.whenStable();
    back.detectChanges();
    expect((draftEl(back.nativeElement)!.querySelector('.d-title') as HTMLInputElement).value).toBe('For w1');
  });

  it('draft restored from localStorage', async () => {
    localStorage.setItem(
      'hmux.boardDraft.w1',
      JSON.stringify({ open: true, expanded: false, title: 'Saved', description: 'd', acceptance: '' }),
    );
    const { el } = await setup(board([]));
    expect((draftEl(el)!.querySelector('.d-title') as HTMLInputElement).value).toBe('Saved');
  });

  it('draft is saved to localStorage, and create clears it', async () => {
    const { el, fixture } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Persist me');
    fixture.detectChanges();
    await new Promise((r) => setTimeout(r, 600));
    expect(JSON.parse(localStorage.getItem('hmux.boardDraft.w1')!).title).toBe('Persist me');
    fixture.detectChanges();
    (el.querySelector('.d-create') as HTMLButtonElement).click();
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r, 600));
    expect(localStorage.getItem('hmux.boardDraft.w1')).toBeNull();
  });

  it('create clears saved draft', async () => {
    const { el, fixture } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Gone');
    fixture.detectChanges();
    (el.querySelector('.d-create') as HTMLButtonElement).click();
    await fixture.whenStable();
    fixture.detectChanges();
    expect(draftEl(el)).toBeNull();
    expect(localStorage.getItem('hmux.boardDraft.w1')).toBeNull();
  });

  describe('New ticket → Plan with AI', () => {
    const open = async (el: HTMLElement, fixture: { detectChanges(): void }) => {
      (el.querySelector('.new-btn') as HTMLButtonElement).click();
      fixture.detectChanges();
      (el.querySelector('.expand') as HTMLButtonElement).click();
      fixture.detectChanges();
      type(el.querySelector('.d-title') as HTMLInputElement, 'Multi-select');
      fixture.detectChanges();
    };

    /** What the real chat pane (inside the plan panel) asks of the api on mount. */
    const chatApi = () => {
      const off = () => Promise.resolve(() => {});
      return {
        setFocusedAgent: vi.fn(async () => {}), acpBlocks: vi.fn(async () => ({ blocks: [], next: 0 })),
        onAcpBlocks: vi.fn(off), onAcpState: vi.fn(off), acpCommands: vi.fn(async () => []), onAcpCommands: vi.fn(off),
        acpConfig: vi.fn(async () => []), onAcpConfig: vi.fn(off), onAcpConfigError: vi.fn(off), acpQueue: vi.fn(async () => []),
        onAcpQueue: vi.fn(off), onAcpNotice: vi.fn(off), getSettings: vi.fn(async () => ({ fontSize: 13 })), onSettingsChanged: vi.fn(off),
        boardConfirms: vi.fn(async () => []), onBoardConfirms: vi.fn(off), acpTeamTasks: vi.fn(async () => []), onAcpSubagents: vi.fn(off),
        authStatus: vi.fn(async () => ({ loggedIn: true })), acpLastReply: vi.fn(async () => null),
      };
    };

    it('saves a draft and opens it in the quick look with the planning chat open', async () => {
      const made = ticket(9, 'backlog', { title: 'Multi-select', proposed: true });
      const { el, fixture, api } = await setup(board([]), {
        boardState: vi.fn().mockResolvedValueOnce(board([])).mockResolvedValue(board([made])),
        ticketCreate: vi.fn(async () => made),
        ticketPlanOpen: vi.fn(async () => 'pl'),
        ticketDetail: vi.fn(async () => ({ ticket: made, run: null, checks: [], events: [] })),
        acpState: vi.fn(async () => ({ type: 'running' })),
        ...chatApi(),
      });
      await open(el, fixture);
      (el.querySelector('hmx-ticket-draft .hmx-plan-btn') as HTMLButtonElement).click();
      for (let i = 0; i < 4; i++) {
        await fixture.whenStable();
        await new Promise((r) => setTimeout(r));
        fixture.detectChanges();
      }
      expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Multi-select', '', '', [], true, 'task');
      expect((api as any).ticketPlanOpen).toHaveBeenCalledWith('w1', 9);
      expect(el.querySelector('hmx-ticket-draft')).toBeNull();
      const d = el.querySelector('hmx-ticket-drawer') as HTMLElement;
      expect(d.getAttribute('aria-label')).toBe('Ticket T-9');
      expect(d.getAttribute('data-plan')).toBe('open');
    });

    it('a create error keeps the draft and opens nothing', async () => {
      const { el, fixture, api } = await setup(board([]), {
        ticketCreate: vi.fn(async () => { throw new Error('nope'); }),
        ticketPlanOpen: vi.fn(async () => 'pl'),
      });
      await open(el, fixture);
      (el.querySelector('hmx-ticket-draft .hmx-plan-btn') as HTMLButtonElement).click();
      await fixture.whenStable();
      fixture.detectChanges();
      expect((api as any).ticketPlanOpen).not.toHaveBeenCalled();
      expect(el.querySelector('hmx-ticket-draft')).toBeTruthy();
      expect(el.querySelector('hmx-ticket-drawer')).toBeNull();
    });
  });

  it('expanded draft renders as centred modal', async () => {
    const { el, fixture } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    const backdrop = el.querySelector('.draft-full') as HTMLElement;
    expect(backdrop.classList).toContain('hmx-modal-backdrop');
    expect(backdrop.getAttribute('role')).toBe('dialog');
    expect(backdrop.querySelector('.hmx-modal.sheet')).toBeTruthy();
  });

  it('cmd-enter creates from full-screen', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Ship it');
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-acc') as HTMLTextAreaElement, 'green');
    el.querySelector('.d-desc')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Ship it', '', 'green', [], false, 'task');
    expect(el.querySelector('hmx-ticket-draft')).toBeNull();
  });

  it('cmd-enter creates from the inline card, once', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(el.querySelector('hmx-ticket-draft .card .hint')!.textContent).toContain('⌘↵');
    expect(el.querySelector('.d-create')!.getAttribute('title')).toBe('Create (⌘↵)');
    const desc = el.querySelector('.d-desc') as HTMLTextAreaElement;
    // No title yet: the shortcut does nothing.
    const empty = new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true });
    desc.dispatchEvent(empty);
    await fixture.whenStable();
    expect(api.ticketCreate).not.toHaveBeenCalled();
    expect(empty.defaultPrevented).toBe(true);
    type(el.querySelector('.d-title') as HTMLInputElement, 'Inline');
    type(desc, 'from the card');
    // From the title too: plain Enter and ⌘↵ must not both fire.
    el.querySelector('.d-title')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketCreate).toHaveBeenCalledTimes(1);
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Inline', 'from the card', '', [], false, 'task');
    expect(el.querySelector('hmx-ticket-draft')).toBeNull();
  });

  it('ctrl-enter creates too', async () => {
    const { el, fixture, api } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Ctrl');
    el.querySelector('.d-desc')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, bubbles: true, cancelable: true }));
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Ctrl', '', '', [], false, 'task');
  });

  it('create error keeps draft', async () => {
    const { el, fixture, api, notes } = await setup(board([]), { ticketCreate: vi.fn(async () => Promise.reject('db locked')) });
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    type(el.querySelector('.d-title') as HTMLInputElement, 'Keep me');
    fixture.detectChanges();
    (el.querySelector('.d-create') as HTMLButtonElement).click();
    await fixture.whenStable();
    fixture.detectChanges();
    expect(api.ticketCreate).toHaveBeenCalled();
    expect(el.querySelector('.d-error')!.textContent).toContain('db locked');
    expect((el.querySelector('.d-title') as HTMLInputElement).value).toBe('Keep me');
    // Also shown, and kept, in the full-screen view.
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    expect(el.querySelector('.draft-full .d-error')!.textContent).toContain('db locked');
    expect(notes).toEqual([]);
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

  it('esc in full-screen collapses, esc inline cancels, board stays open', async () => {
    const { el, fixture } = await setup(board([]));
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    let reached = false;
    const spy = () => (reached = true);
    document.body.addEventListener('keydown', spy);
    const esc = () => new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    type(el.querySelector('.d-title') as HTMLInputElement, 'x');
    (el.querySelector('.expand') as HTMLButtonElement).click();
    fixture.detectChanges();
    el.querySelector('.d-title')!.dispatchEvent(esc());
    fixture.detectChanges();
    expect(el.querySelector('.draft-full')).toBeNull();
    expect((el.querySelector('.d-title') as HTMLInputElement).value).toBe('x');
    el.querySelector('.d-title')!.dispatchEvent(esc());
    fixture.detectChanges();
    document.body.removeEventListener('keydown', spy);
    expect(el.querySelector('hmx-ticket-draft')).toBeNull();
    expect(reached).toBe(false);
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

  it('a dropped file lands in the open form description', async () => {
    let drop: (e: { type: string; paths: string[] }) => void = () => {};
    const { el, fixture } = await setup(board([]), {
      onFileDrop: vi.fn(async (cb: typeof drop) => ((drop = cb), () => {})),
    });
    (el.querySelector('.new-btn') as HTMLButtonElement).click();
    fixture.detectChanges();
    drop({ type: 'drop', paths: ['/a/My File.txt'] });
    fixture.detectChanges();
    expect((el.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('"/a/My File.txt"');
  });

  describe('screenshots', () => {
    const shots = (el: HTMLElement) => [...el.querySelectorAll('hmx-ticket-draft .shot')].map((s) => s.getAttribute('title'));
    const open = async (over: Record<string, unknown> = {}) => {
      let drop: (e: { type: string; paths: string[] }) => void = () => {};
      const s = await setup(board([]), { onFileDrop: vi.fn(async (cb: typeof drop) => ((drop = cb), () => {})), ...over });
      (s.el.querySelector('.new-btn') as HTMLButtonElement).click();
      s.fixture.detectChanges();
      return { ...s, drop: (paths: string[]) => (drop({ type: 'drop', paths }), s.fixture.detectChanges()) };
    };

    it('dropped images become screenshots, up to five; the rest go to the description', async () => {
      const { el, fixture, drop } = await open();
      drop(['/a/1.png', '/a/notes.md', '/a/2.JPG']);
      expect(shots(el)).toEqual(['/a/1.png', '/a/2.JPG']);
      expect((el.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('/a/notes.md');
      drop(['/a/3.gif', '/a/4.webp', '/a/5.jpeg', '/a/6.png']);
      expect(shots(el)).toEqual(['/a/1.png', '/a/2.JPG', '/a/3.gif', '/a/4.webp', '/a/5.jpeg']);
      expect((el.querySelector('.d-desc') as HTMLTextAreaElement).value).toBe('/a/notes.md\n/a/6.png');
      // Full: no Add button.
      expect(el.querySelector('.shot-add')).toBeNull();
      expect(el.querySelector('.shot-count')?.textContent).toBe('5/5');
      await fixture.whenStable();
      fixture.detectChanges();
      expect(el.querySelector<HTMLImageElement>('.shot img')!.src).toContain('data:image/png');
    });

    it('picked screenshots are sent with the ticket and can be removed first', async () => {
      const pickImages = vi.fn(async () => ['/p/a.png', '/p/b.png', '/p/readme.txt']);
      const { el, fixture, api } = await open({ pickImages });
      (el.querySelector('.shot-add') as HTMLButtonElement).click();
      await fixture.whenStable();
      fixture.detectChanges();
      expect(shots(el)).toEqual(['/p/a.png', '/p/b.png']);
      expect(el.querySelector('.shot-note')?.textContent).toContain('PNG, JPEG, GIF or WebP');
      (el.querySelector('.shot-remove[aria-label="Remove a.png"]') as HTMLButtonElement).click();
      fixture.detectChanges();
      expect(shots(el)).toEqual(['/p/b.png']);
      type(el.querySelector('.d-title') as HTMLInputElement, 'Look at this');
      fixture.detectChanges();
      (el.querySelector('.d-create') as HTMLButtonElement).click();
      await fixture.whenStable();
      expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Look at this', '', '', ['/p/b.png'], false, 'task');
    });

    it('a pasted image is saved and attached', async () => {
      const { el, fixture, api } = await open();
      const file = new File([new Uint8Array([1, 2, 3])], 'image.png', { type: 'image/png' });
      const ev = new Event('paste', { bubbles: true, cancelable: true });
      Object.defineProperty(ev, 'clipboardData', {
        value: { items: [{ kind: 'file', type: 'image/png', getAsFile: () => file }] },
      });
      el.querySelector('.d-desc')!.dispatchEvent(ev);
      expect(ev.defaultPrevented).toBe(true);
      await vi.waitFor(() => expect(api.savePastedImage).toHaveBeenCalledWith('AQID', 'image/png'));
      await fixture.whenStable();
      fixture.detectChanges();
      expect(shots(el)).toEqual(['/data/pasted/pasted-1.png']);
    });

    it('screenshots survive in the saved draft', async () => {
      localStorage.setItem('hmux.boardDraft.w1', JSON.stringify({ open: true, title: 't', screenshots: ['/x/1.png', 7] }));
      const { el } = await setup(board([]));
      expect(shots(el)).toEqual(['/x/1.png']);
      localStorage.removeItem('hmux.boardDraft.w1');
    });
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
