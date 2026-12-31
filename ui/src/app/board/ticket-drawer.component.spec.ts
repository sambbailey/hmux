import { BoardService } from './board.service';
import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AcpTabState, HmuxApi, TicketDetailDto, TicketDto, TicketEventDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { TicketDrawerComponent, eventLine } from './ticket-drawer.component';

function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 4, title: 'Fix it', description: 'Some **bold** text', acceptance: '', state: 'in_progress', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 0, agentId: 'a1', branch: 'b', diffStat: null, checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}

function ev(id: number, kind: string, payload: unknown): TicketEventDto {
  return { id, ms: id * 1000, kind, payload };
}

/** Let the mocked api promises resolve, then render. */
async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
}

async function setup(t: TicketDto, detail: Partial<TicketDetailDto> = {}, acp: AcpTabState = { type: 'running' }, rel: { subtasks?: TicketDto[]; parent?: TicketDto | null } = {}) {
  const api = {
    ticketDetail: vi.fn(async () => ({ ticket: t, run: null, checks: [], events: [], ...detail }) as TicketDetailDto),
    ticketAnswer: vi.fn(async () => {}),
    ticketOpenFile: vi.fn(async () => {}),
    ticketReset: vi.fn(async () => {}),
    ticketResume: vi.fn(async () => {}),
    ticketDelete: vi.fn(async () => {}),
    ticketUpdate: vi.fn(async () => {}),
    ticketStart: vi.fn(async () => {}),
    ticketReady: vi.fn(async () => {}),
    ticketPlanChangeApprove: vi.fn(async () => {}),
    ticketPlanApprove: vi.fn(async (): Promise<string | null> => null),
    ticketCreate: vi.fn(async () => ticket()),
    acpState: vi.fn(async () => acp),
    acpPermission: vi.fn(async () => {}),
    imagePreview: vi.fn(async (p: string) => `data:image/png;base64,${btoa(p)}`),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(TicketDrawerComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticket', t);
  f.componentRef.setInput('subtasks', rel.subtasks ?? []);
  f.componentRef.setInput('parent', rel.parent ?? null);
  const out = { closed: 0, opened: [] as string[] };
  f.componentInstance.closed.subscribe(() => out.closed++);
  f.componentInstance.openTab.subscribe((id: string) => out.opened.push(id));
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await flush(f);
  return { f, el: f.nativeElement as HTMLElement, api, out };
}

const click = (el: Element | null) => (el as HTMLElement).click();
const btn = (el: HTMLElement, text: string) => [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === text) ?? null;

describe('TicketDrawerComponent', () => {
  it('says where the ticket runs, for a linked workspace only', async () => {
    const { el } = await setup(ticket({ state: 'in_progress' }));
    expect(el.querySelector<HTMLElement>('.rail hmx-runs-on')!.hidden).toBe(true);
  });
  it('timeline lists events in order', async () => {
    const { el } = await setup(ticket(), {
      events: [
        ev(1, 'state', { from: 'backlog', to: 'in_progress', reason: 'started' }),
        ev(2, 'progress', { text: 'writing tests' }),
        ev(3, 'ask', { question: 'Which db?' }),
        ev(4, 'answer', { answer: 'sqlite' }),
        ev(5, 'checks_failed', { output_tail: 'boom' }),
        ev(6, 'error', { error: 'kaput' }),
      ],
    });
    const rows = [...el.querySelectorAll('.event')].map((n) => n.textContent ?? '');
    expect(rows.length).toBe(6);
    expect(rows[0]).toContain('in_progress');
    expect(rows[1]).toContain('writing tests');
    expect(rows[2]).toContain('Which db?');
    expect(rows[3]).toContain('sqlite');
    expect(rows[4]).toContain('Checks failed');
    expect(rows[5]).toContain('kaput');
  });

  it('shows the ticket screenshots as thumbnails', async () => {
    const { el, f, api } = await setup(ticket({ screenshots: ['/s/screenshot-1.png', '/s/screenshot-2.png'] }));
    await flush(f);
    const imgs = [...el.querySelectorAll<HTMLImageElement>('.shot img')];
    expect(imgs.map((i) => i.src)).toEqual([`data:image/png;base64,${btoa('/s/screenshot-1.png')}`, `data:image/png;base64,${btoa('/s/screenshot-2.png')}`]);
    expect(api.imagePreview).toHaveBeenCalledTimes(2);
  });

  it('no screenshots section without screenshots', async () => {
    const { el } = await setup(ticket());
    expect(el.textContent).not.toContain('Screenshots');
  });

  it('renders the description as markdown', async () => {
    const { el } = await setup(ticket());
    expect(el.querySelector('.desc strong')?.textContent).toBe('bold');
  });

  it('a Backlog ticket whose start failed shows the whole reason', async () => {
    const reason = 'setup failed: npm ERR! code ENOENT\nnpm ci';
    const { el } = await setup(ticket({ state: 'backlog', agentId: null, blockedKind: 'start', blockedDetail: reason }));
    const sec = el.querySelector('section.blocked.start-failed');
    expect(sec?.querySelector('.sec-title')?.textContent).toBe('Couldn’t start');
    expect(sec?.querySelector('.q')?.textContent).toBe(reason);
    expect(sec?.querySelector('textarea')).toBeNull();
  });

  it('a Backlog ticket held by a full disk says so with the reason', async () => {
    const reason = 'git worktree failed: No space left on device';
    const { el } = await setup(ticket({ state: 'backlog', agentId: null, blockedKind: 'disk', blockedDetail: reason }));
    const sec = el.querySelector('section.start-failed');
    expect(sec?.querySelector('.sec-title')?.textContent).toBe('Waiting for disk space');
    expect(sec?.querySelector('.q')?.textContent).toBe(reason);
    TestBed.resetTestingModule();
    const plain = await setup(ticket({ state: 'backlog', agentId: null }));
    expect(plain.el.querySelector('section.start-failed')).toBeNull();
  });

  it('an answered ticket waiting for a slot says so and starts now on purpose', async () => {
    const { f, el, api } = await setup(ticket({ subStatus: 'waiting for slot' }));
    const line = [...el.querySelectorAll('section.waiting')].find((s) => s.textContent?.includes('Answered, waiting for a slot'));
    expect(line).toBeTruthy();
    const start = [...line!.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Start now')!;
    start.click();
    await flush(f);
    expect(api.ticketStart).toHaveBeenCalledWith('w1', 4);
    TestBed.resetTestingModule();
    const running = await setup(ticket());
    expect(running.el.textContent).not.toContain('Answered, waiting for a slot');
  });

  it('answer box only when blocked by ask', async () => {
    const asked = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Which db?' }));
    expect(asked.el.querySelector('textarea.answer')).toBeTruthy();
    expect(asked.el.textContent).toContain('Which db?');
    TestBed.resetTestingModule();
    const plain = await setup(ticket());
    expect(plain.el.querySelector('textarea.answer')).toBeNull();
  });

  it('puts the question above the plan', async () => {
    const plan: TicketDto['plan'] = [{ n: 1, title: 'One', files: [], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '' }];
    const { el } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Which db?', plan, planApprovedMs: 1, planStage: 'approved' }));
    const blocked = el.querySelector('.blocked')!;
    const planSec = el.querySelector('.plan-sec')!;
    expect(planSec).toBeTruthy();
    expect(blocked.compareDocumentPosition(planSec) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('an approval gets Approve and Request changes, detail folded and an Open button', async () => {
    const events = [ev(1, 'ask', { question: 'Approve the mock?', detail: 'Long background', file: 'docs/m.html', approval: true })];
    const { f, el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Approve the mock?' }), { events });
    await flush(f);
    expect(el.querySelector('textarea.answer')).toBeNull();
    expect(el.querySelector('details.more')?.textContent).toContain('Long background');
    click(btn(el, 'Open file'));
    expect(api.ticketOpenFile).toHaveBeenCalledWith('w1', 4, 'docs/m.html');
    click(btn(el, 'Approve'));
    expect(api.ticketAnswer).toHaveBeenCalledWith('w1', 4, 'Approved. Go ahead.');
  });

  it('Request changes opens the box and sends the note', async () => {
    const events = [ev(1, 'ask', { question: 'Approve the mock?', approval: true })];
    const { f, el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Approve the mock?' }), { events });
    await flush(f);
    click(btn(el, 'Request changes'));
    f.detectChanges();
    const ta = el.querySelector('textarea.answer') as HTMLTextAreaElement;
    ta.value = 'bigger dots';
    ta.dispatchEvent(new Event('input'));
    f.detectChanges();
    click(btn(el, 'Send'));
    expect(api.ticketAnswer).toHaveBeenCalledWith('w1', 4, 'Changes requested: bigger dots');
  });

  it('sends the typed answer', async () => {
    const { f, el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Q' }));
    const ta = el.querySelector('textarea.answer') as HTMLTextAreaElement;
    ta.value = 'sqlite';
    ta.dispatchEvent(new Event('input'));
    f.detectChanges();
    click(btn(el, 'Answer'));
    expect(api.ticketAnswer).toHaveBeenCalledWith('w1', 4, 'sqlite');
  });

  it('resume button on a stopped block sends the optional note', async () => {
    const { f, el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'stopped', blockedDetail: 'agent stopped without finishing' }));
    expect(el.querySelector('textarea.answer')).toBeNull();
    click(btn(el, 'Resume'));
    await flush(f);
    expect(api.ticketResume).toHaveBeenCalledWith('w1', 4, undefined);
    const ta = el.querySelector('textarea.note') as HTMLTextAreaElement;
    ta.value = ' keep going ';
    ta.dispatchEvent(new Event('input'));
    f.detectChanges();
    click(btn(el, 'Resume'));
    await flush(f);
    expect(api.ticketResume).toHaveBeenLastCalledWith('w1', 4, 'keep going');
  });

  it('ask block offers Answer and Resume; others only Resume', async () => {
    const asked = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Q' }));
    expect(btn(asked.el, 'Answer')).toBeTruthy();
    click(btn(asked.el, 'Resume'));
    expect(asked.api.ticketResume).toHaveBeenCalledWith('w1', 4, undefined);
    TestBed.resetTestingModule();
    const running = await setup(ticket());
    expect(btn(running.el, 'Resume')).toBeNull();
    expect(btn(running.el, 'Answer')).toBeNull();
  });

  it('a failed resume shows the error', async () => {
    const { f, el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'error', blockedDetail: 'x' }));
    api.ticketResume.mockRejectedValueOnce(new Error('tab gone'));
    click(btn(el, 'Resume'));
    await flush(f);
    expect(el.textContent).toContain('tab gone');
  });

  it('done tickets have no reset', async () => {
    const { el } = await setup(ticket({ state: 'done' }));
    expect(btn(el, 'Reset')).toBeNull();
  });

  it('permission block shows the card options and answers via acp', async () => {
    const acp: AcpTabState = {
      type: 'permission', request_id: 'r1', title: 'run rm -rf x',
      options: [{ id: 'o1', label: 'Allow', kind: 'allow_once' }, { id: 'o2', label: 'Deny', kind: 'reject_once' }],
    };
    const { el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'permission', blockedDetail: 'x' }), {}, acp);
    expect(api.acpState).toHaveBeenCalledWith('a1');
    expect(el.textContent).toContain('run rm -rf x');
    expect(el.querySelector('textarea.answer')).toBeNull();
    click(btn(el, 'Deny'));
    expect(api.acpPermission).toHaveBeenCalledWith('a1', 'r1', 'o2');
  });

  it('permission block without an open card shows only the reason', async () => {
    const { el } = await setup(ticket({ state: 'blocked', blockedKind: 'permission', blockedDetail: 'needs approval' }));
    expect(el.textContent).toContain('needs approval');
    expect(btn(el, 'Allow')).toBeNull();
  });

  it('latest check output is collapsible', async () => {
    const { el } = await setup(ticket(), {
      checks: [{ command: 'npm test', exitCode: 1, timedOut: false, outputTail: 'FAILED x', startedMs: 0, endedMs: 1 }],
    });
    expect(el.querySelector('details.check pre')?.textContent).toContain('FAILED x');
  });

  it('open tab emits the agent id', async () => {
    const { el, out } = await setup(ticket());
    click(btn(el, 'Open tab'));
    expect(out.opened).toEqual(['a1']);
  });

  it('reset asks to confirm first', async () => {
    const { f, el, api } = await setup(ticket());
    click(btn(el, 'Reset'));
    f.detectChanges();
    expect(api.ticketReset).not.toHaveBeenCalled();
    expect(el.querySelector('hmx-confirm-dialog [role=alertdialog] h2')?.textContent).toBe('Reset T-4?');
    click(btn(el.querySelector('hmx-confirm-dialog') as HTMLElement, 'Reset'));
    expect(api.ticketReset).toHaveBeenCalledWith('w1', 4);
  });

  it('delete a running ticket warns about its agent and worktree, then closes', async () => {
    const { f, el, api, out } = await setup(ticket());
    click(btn(el, 'Delete'));
    f.detectChanges();
    expect(api.ticketDelete).not.toHaveBeenCalled();
    expect(el.textContent).toContain('Stops its agent and deletes its worktree and branch');
    expect(el.querySelector('hmx-confirm-dialog [role=alertdialog] h2')?.textContent).toBe('Delete T-4?');
    // Arrow keys in the dialog stay there: the ticket does not step behind it.
    el.querySelector('hmx-confirm-dialog button')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    click(btn(el.querySelector('hmx-confirm-dialog') as HTMLElement, 'Delete'));
    await flush(f);
    expect(api.ticketDelete).toHaveBeenCalledWith('w1', 4);
    expect(out.closed).toBe(1);
  });

  it('delete a backlog or done ticket without the teardown warning', async () => {
    for (const state of ['backlog', 'done'] as const) {
      TestBed.resetTestingModule();
      const { f, el, api } = await setup(ticket({ state, agentId: null }));
      click(btn(el, 'Delete'));
      f.detectChanges();
      expect(el.textContent).not.toContain('Stops its agent');
      click(btn(el.querySelector('hmx-confirm-dialog') as HTMLElement, 'Delete'));
      expect(api.ticketDelete).toHaveBeenCalledWith('w1', 4);
    }
  });

  it('no delete while checks or a merge are in flight', async () => {
    for (const subStatus of ['running checks', 'checking and reviewing', 'merging']) {
      TestBed.resetTestingModule();
      const { el } = await setup(ticket({ subStatus }));
      expect(btn(el, 'Delete')).toBeNull();
    }
  });

  it('shows a merge waiting for the main checkout', async () => {
    expect(eventLine(ev(1, 'review_raised', { ticket: 9, label: 'T-2.3' })).label).toBe('Reviewer raised T-2.3');
    expect(eventLine(ev(1, 'review_raised', { ticket: 9 })).label).toBe('Reviewer raised T-9');
    expect(eventLine(ev(1, 'wait_merged', { branch: 'side' }))).toEqual({ label: 'Branch merged', detail: 'side' });
    expect(eventLine(ev(1, 'wait_gone', { branch: 'side', reason: 'side was deleted.' }))).toEqual({ label: 'Branch deleted', detail: 'side was deleted.' });
    expect(eventLine(ev(1, 'merge_waiting', { error: 'commit or stash your changes to a.txt' }))).toEqual({
      label: 'Waiting for main checkout', detail: 'commit or stash your changes to a.txt',
    });
    const { el } = await setup(ticket({ state: 'review', subStatus: 'waiting for main checkout' }));
    expect(el.textContent).toContain('Waiting for main checkout');
    expect(btn(el, 'Delete')).not.toBeNull();
  });

  it('shows what the agent settled itself, with its level', () => {
    expect(eventLine(ev(1, 'ask', { question: 'quit it?', must_ask_label: 'Interrupts you' })).label).toBe('Must ask · Interrupts you');
    expect(eventLine(ev(1, 'ask', { question: 'quit it?', must_ask_label: null })).label).toBe('Asked');
    expect(eventLine(ev(1, 'decided', { question: 'which db?', decision: 'sqlite', level: 5 }))).toEqual({
      label: 'Agent decided (level 5)', detail: 'which db?\nsqlite',
    });
    expect(eventLine(ev(2, 'plan_change_applied', { n: 2, reason: 'no such API', level: 4 }))).toEqual({
      label: 'Plan updated (level 4)', detail: 'Step 2: no such API',
    });
  });

  it('says which changes came from the linked Mac', () => {
    const line = (tool: string) => eventLine(ev(1, 'linked_chat', { tool }));
    expect(line('board_send_back')).toEqual({ label: 'Sent back by a chat on the linked Mac', detail: '' });
    expect(line('board_approve_plan').label).toBe('Plan approved by a chat on the linked Mac');
    expect(line('board_new_thing').label).toBe('Changed by a chat on the linked Mac');
  });

  it('escape closes the drawer', async () => {
    const { el, out } = await setup(ticket());
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(out.closed).toBe(1);
  });

  it('a permission option cannot be sent twice while the answer is in flight', async () => {
    const acp: AcpTabState = {
      type: 'permission', request_id: 'r1', title: 'run x',
      options: [{ id: 'o1', label: 'Allow', kind: 'allow_once' }, { id: 'o2', label: 'Deny', kind: 'reject_once' }],
    };
    const { el, api } = await setup(ticket({ state: 'blocked', blockedKind: 'permission', blockedDetail: 'x' }), {}, acp);
    click(btn(el, 'Allow'));
    click(btn(el, 'Allow'));
    click(btn(el, 'Deny'));
    expect(api.acpPermission).toHaveBeenCalledTimes(1);
  });

  it('failed permission answer keeps options', async () => {
    const acp: AcpTabState = {
      type: 'permission', request_id: 'r1', title: 'run x',
      options: [{ id: 'o1', label: 'Allow', kind: 'allow_once' }, { id: 'o2', label: 'Deny', kind: 'reject_once' }],
    };
    const { f, el } = await setup(ticket({ state: 'blocked', blockedKind: 'permission', blockedDetail: 'x' }), {}, acp);
    (f.componentRef.injector.get(HmuxApi) as unknown as { acpPermission: ReturnType<typeof vi.fn> }).acpPermission.mockRejectedValueOnce(new Error('gone'));
    click(btn(el, 'Allow'));
    await flush(f);
    expect(btn(el, 'Allow')).toBeTruthy();
    expect(el.querySelector('.error')?.textContent).toContain('gone');
  });

  describe('waiting for a parent', () => {
    const entry = (label: string, ticketId: number | null = null, done = false) => ({ label, ticketId, status: '', done, problem: null });
    const waiting = (waitsFor = [entry('T-3', 3)]) =>
      ticket({ state: 'backlog', agentId: null, startsAfter: waitsFor.find((w) => w.ticketId)?.ticketId ?? null, waiting: true, waitsFor });
    const line = (el: Element) => el.querySelector('.waiting .names')?.textContent?.trim();

    it('names one, two and three waits on one line', async () => {
      for (const [list, words] of [
        [[entry('T-37', 37)], 'Starts after T-37'],
        [[entry('T-37', 37), entry('planning-page')], 'Starts after T-37 and planning-page'],
        [[entry('T-37', 37), entry('T-1.1', 8), entry('side')], 'Starts after T-37, T-1.1 and side'],
      ] as const) {
        const { el } = await setup(waiting([...list]));
        expect(line(el)).toBe(words);
        expect(el.querySelector('.waiting .names')?.getAttribute('title')).toBe(words);
        TestBed.resetTestingModule();
      }
    });

    it('leaves out what is finished', async () => {
      const { el } = await setup(waiting([entry('T-37', 37, true), entry('planning-page')]));
      expect(line(el)).toBe('Starts after planning-page');
    });

    it('opens a waited-for ticket; a branch is plain text', async () => {
      const { f, el } = await setup(waiting([entry('T-3', 3), entry('side')]));
      const opened: number[] = [];
      f.componentInstance.openTicket.subscribe((n: number) => opened.push(n));
      const links = el.querySelectorAll('.waiting .link');
      expect(links.length).toBe(1);
      click(links[0] as HTMLElement);
      expect(opened).toEqual([3]);
    });

    it('a branch alone still offers Start now, and the line disappears', async () => {
      const { f, el, api } = await setup(waiting([entry('planning-page')]));
      expect(line(el)).toBe('Starts after planning-page');
      click(btn(el, 'Start now'));
      await flush(f);
      expect(api.ticketStart).toHaveBeenCalledWith('w1', 4);
      expect(el.querySelector('.waiting')).toBeNull();
    });

    it('still names the one ticket an older server sends', async () => {
      const { el } = await setup(ticket({ state: 'backlog', agentId: null, startsAfter: 3, waiting: true }));
      expect(line(el)).toBe('Starts after T-3');
    });

    it('has no line for a non-waiting ticket', async () => {
      const { el } = await setup(ticket({ state: 'backlog', agentId: null, startsAfter: 3, waiting: false }));
      expect(el.querySelector('.waiting')).toBeNull();
      expect(btn(el, 'Start now')).toBeFalsy();
    });
  });

  describe('backlog edit and start', () => {
    const backlog = () => ticket({ state: 'backlog', agentId: null, acceptance: 'Does X', proposed: true });
    const type = (el: Element | null, v: string) => {
      const i = el as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event('input'));
    };

    it('Mark ready queues a draft without starting it; absent for a non-draft', async () => {
      const { f, el, api } = await setup(backlog());
      click(btn(el, 'Mark ready'));
      await flush(f);
      expect(api.ticketReady).toHaveBeenCalledWith('w1', 4);
      expect(api.ticketStart).not.toHaveBeenCalled();
    });

    it('no Mark ready for a non-draft backlog ticket', async () => {
      const { el } = await setup(ticket({ state: 'backlog', agentId: null, proposed: false }));
      expect(btn(el, 'Mark ready')).toBeFalsy();
    });

    it('saves edited title, description and acceptance', async () => {
      const { f, el, api } = await setup(backlog());
      click(btn(el, 'Edit'));
      f.detectChanges();
      expect((el.querySelector('.edit-title') as HTMLInputElement).value).toBe('Fix it');
      type(el.querySelector('.edit-title'), ' New title ');
      type(el.querySelector('.edit-desc'), 'New desc');
      type(el.querySelector('.edit-acceptance'), 'New acc');
      f.detectChanges();
      click(btn(el, 'Save'));
      await flush(f);
      expect(api.ticketUpdate).toHaveBeenCalledWith('w1', 4, { title: 'New title', description: 'New desc', acceptance: 'New acc' });
      expect(el.querySelector('.edit-title')).toBeNull();
    });

    it('cancel discards; empty title blocks save; errors keep the form', async () => {
      const { f, el, api } = await setup(backlog());
      click(btn(el, 'Edit'));
      f.detectChanges();
      type(el.querySelector('.edit-title'), '  ');
      f.detectChanges();
      expect((btn(el, 'Save') as HTMLButtonElement).disabled).toBe(true);
      click(btn(el, 'Cancel'));
      f.detectChanges();
      expect(el.querySelector('.edit-title')).toBeNull();
      expect(api.ticketUpdate).not.toHaveBeenCalled();

      api.ticketUpdate.mockRejectedValueOnce(new Error('nope'));
      click(btn(el, 'Edit'));
      f.detectChanges();
      click(btn(el, 'Save'));
      await flush(f);
      expect(el.querySelector('.edit-title')).not.toBeNull();
      expect(el.querySelector('.error')?.textContent).toContain('nope');
    });

    it('Start calls ticketStart', async () => {
      const { f, el, api } = await setup(backlog());
      click(btn(el, 'Start'));
      await flush(f);
      expect(api.ticketStart).toHaveBeenCalledWith('w1', 4);
    });

    it('started tickets are read-only', async () => {
      for (const state of ['in_progress', 'blocked', 'review', 'done'] as const) {
        TestBed.resetTestingModule();
        const { el } = await setup(ticket({ state }));
        expect(btn(el, 'Edit')).toBeNull();
        expect(btn(el, 'Start')).toBeNull();
      }
    });
  });

  describe('epics', () => {
    const epic = (over: Partial<TicketDto> = {}) => ticket({ id: 90, kind: 'epic', state: 'backlog', branch: null, agentId: null, title: 'Big thing', ...over });
    const sub = (id: number, n: number, over: Partial<TicketDto> = {}) => ticket({ id, parentId: 90, subtaskIndex: n, title: `Part ${n}`, state: 'backlog', ...over });

    it('lists sub-tasks and adds one', async () => {
      const { el, f, api } = await setup(epic({ subtaskIds: [91] }), {}, { type: 'running' }, { subtasks: [sub(91, 1)] });
      const rows = [...el.querySelectorAll('.sub-row')].map((r) => [...r.children].map((c) => c.textContent?.trim()).join(' '));
      expect(rows).toEqual(['T-90.1 Part 1 Backlog']);
      click(btn(el, 'Add sub-task'));
      f.detectChanges();
      const set = (sel: string, v: string) => {
        const n = el.querySelector<HTMLInputElement | HTMLTextAreaElement>(sel)!;
        n.value = v;
        n.dispatchEvent(new Event('input'));
      };
      set('.add-title', 'Part 2');
      set('.add-desc', 'do it');
      set('.add-acc', 'works');
      f.detectChanges();
      click(btn(el, 'Add'));
      await flush(f);
      expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Part 2', 'do it', 'works', [], false, 'task', 90);
    });

    it('warns that an epic has no check command, only when none is set', async () => {
      const msg = "No check command: tests won't run automatically. Set one in board settings.";
      const t = epic({ subtaskIds: [3] });
      const on = await setup(t);
      expect(on.el.textContent).not.toContain(msg);
      on.f.componentRef.setInput('noCheckCommand', true);
      on.f.detectChanges();
      expect(on.el.querySelector('.no-check')?.textContent).toContain(msg);
    });

    it('warns for a running epic in the side column', async () => {
      const on = await setup(epic({ state: 'in_progress', agentId: 'a1', subtaskIds: [3] }));
      on.f.componentRef.setInput('noCheckCommand', true);
      on.f.detectChanges();
      const line = on.el.querySelector('.no-check') as HTMLElement;
      expect(line).toBeTruthy();
      expect(line.closest('.rail')).not.toBeNull();
    });

    it('does not warn about a check command on a plain ticket', async () => {
      const task = await setup(ticket({ state: 'backlog', agentId: null }));
      task.f.componentRef.setInput('noCheckCommand', true);
      task.f.detectChanges();
      expect(task.el.querySelector('.no-check')).toBeNull();
    });

    it('disables Start for epic without sub-tasks', async () => {
      const { el } = await setup(epic({ subtaskIds: [] }));
      const start = btn(el, 'Start') as HTMLButtonElement;
      expect(start.disabled).toBe(true);
      expect(start.title).toBe('Add sub-tasks first');
    });

    it('enables Start once the epic has sub-tasks', async () => {
      const { el } = await setup(epic({ subtaskIds: [91] }), {}, { type: 'running' }, { subtasks: [sub(91, 1)] });
      expect((btn(el, 'Start') as HTMLButtonElement).disabled).toBe(false);
    });

    it('links a sub-task to its epic', async () => {
      const parent = epic();
      const { el, f } = await setup(sub(91, 1), {}, { type: 'running' }, { parent });
      const link = el.querySelector<HTMLButtonElement>('.part-of .link')!;
      expect(el.querySelector('.part-of')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('Part of T-90 Big thing');
      const opened: number[] = [];
      f.componentInstance.openTicket.subscribe((n: number) => opened.push(n));
      link.click();
      expect(opened).toEqual([90]);
    });
  });

  describe('field rail', () => {
    const labels = (el: HTMLElement) => [...el.querySelectorAll('.rail .fk')].map((n) => n.textContent?.trim());
    const value = (el: HTMLElement, k: string) => [...el.querySelectorAll('.rail .field')].find((f) => f.querySelector('.fk')?.textContent?.trim() === k)?.querySelector('.fv')?.textContent?.replace(/\s+/g, ' ').trim();

    it('lists Status, Agent, Branch, Changes and Time for a running ticket', async () => {
      const { el } = await setup(ticket({ branch: 'ticket/142-drag', diffStat: [6, 214, 38], agentId: 'a1' }));
      expect(labels(el)).toEqual(['Status', 'Agent', 'Branch', 'Changes', 'Time']);
      expect(value(el, 'Status')).toBe('In progress');
      expect(value(el, 'Branch')).toBe('ticket/142-drag');
      expect(value(el, 'Changes')).toContain('+214');
      expect(value(el, 'Changes')).toContain('−38');
    });

    it('Changes come from the details, as the board has none for a running ticket', async () => {
      const t = ticket({ branch: 'b', diffStat: null });
      const { el } = await setup(t, { ticket: { ...t, diffStat: [3, 20, 5] } });
      expect(value(el, 'Changes')).toBe('3 files +20−5');
    });

    it('leaves out rows with nothing to show', async () => {
      const { el } = await setup(ticket({ state: 'backlog', branch: null, agentId: null }));
      expect(labels(el)).toEqual(['Status']);
    });

    it('the action buttons sit in the top bar', async () => {
      const { el } = await setup(ticket({ state: 'backlog', branch: null, agentId: null }));
      expect(el.querySelector('hmx-ticket-bar .acts')?.textContent).toContain('Start');
      expect(el.querySelector('.main')?.textContent).not.toContain('Start');
    });
  });


  it('a Backlog ticket with no description says so in one quiet line', async () => {
    const { el } = await setup(ticket({ state: 'backlog', description: '', agentId: null, branch: null }));
    expect(el.querySelector('.desc-empty')?.textContent?.trim()).toBe('No description yet.');
    TestBed.resetTestingModule();
    const started = await setup(ticket({ description: '' }));
    expect(started.el.querySelector('.desc-empty')).toBeNull();
  });

  it('drawer_uses_top_bar_with_actions', async () => {
    const { el } = await setup(ticket({ state: 'in_progress', title: 'Zero-intervention tickets' }));
    const bar = el.querySelector('hmx-ticket-bar')!;
    expect(bar).not.toBeNull();
    expect(bar.querySelector('.tt')?.textContent?.trim()).toBe('Zero-intervention tickets');
    const acts = [...bar.querySelectorAll('.acts button')].map((b) => b.textContent?.trim());
    expect(acts).toContain('Reset');
    expect(acts).toContain('Delete');
    expect(el.querySelector('.hero .title, .rail-actions')).toBeNull();
  });

  it('drawer_has_no_planning_chat_or_plan_button', async () => {
    const { el } = await setup(ticket({ state: 'in_progress', planApprovedMs: 5, planStage: 'approved' }));
    expect(el.querySelector('hmx-plan-panel, hmx-plan-card, .hmx-plan-btn, .plan-row, .hints')).toBeNull();
    expect(el.textContent).not.toContain('Plan with AI');
  });

  describe('approved plan', () => {
    const plan: TicketDto['plan'] = [{ n: 1, title: 'Step 1', files: ['a.rs'], newFiles: [], check: '', sub: null, status: 'done', note: '' }, { n: 2, title: 'Step 2', files: ['a.rs'], newFiles: [], check: '', sub: null, status: 'done', note: '' }, { n: 3, title: 'Step 3', files: ['a.rs'], newFiles: [], check: '', sub: null, status: 'pending', note: '' }] as any;
    const change = { n: 3, reason: 'Tabs live in workspace.rs', before: plan[2], after: { ...plan[2], files: ['workspace.rs', 'a.rs'] } } as any;

    it('drawer_shows_building_steps', async () => {
      const { el } = await setup(ticket({ plan, planApprovedMs: 5, planStage: 'approved' }));
      const steps = el.querySelector('hmx-plan-steps')!;
      expect(steps.querySelector('.hmx-plan-progress')?.textContent).toContain('2 / 3');
      expect(steps.querySelectorAll('.hmx-plan-step').length).toBe(3);
      expect(steps.querySelector('.hmx-plan-change')).toBeNull();
    });

    it('an approved epic counts done steps from its sub-tasks copies', async () => {
      const epicPlan = [
        { ...plan[0], status: 'todo', sub: 7 },
        { ...plan[1], status: 'todo', sub: 7 },
        { ...plan[2], status: 'todo', sub: null },
      ] as any;
      const copy = [{ ...plan[0], sub: 7, status: 'done' }, { ...plan[1], sub: 7, status: 'done' }] as any;
      const sub = ticket({ id: 7, parentId: 4, plan: copy, planApprovedMs: 5 } as any);
      const { el } = await setup(ticket({ kind: 'epic', plan: epicPlan, planApprovedMs: 5, planStage: 'approved' }), {}, { type: 'running' }, { subtasks: [sub] });
      expect(el.querySelector('hmx-plan-steps .hmx-plan-progress')?.textContent).toContain('2 / 3');
    });

    it('a ticket with no plan has no Plan section', async () => {
      expect((await setup(ticket())).el.querySelector('hmx-plan-steps')).toBeNull();
    });


    it('drawer_change_card_approves', async () => {
      const { f, el, api } = await setup(ticket({ plan, planApprovedMs: 5, planChange: change, state: 'blocked', blockedKind: 'ask', blockedDetail: 'Plan change' }));
      expect(el.querySelector('.hmx-plan-change-h')?.textContent).toContain('Plan change for step 3');
      click(btn(el, 'Approve change'));
      await flush(f);
      expect((api as any).ticketPlanChangeApprove).toHaveBeenCalledWith('w1', 4);
    });

    it('Reply on the change card focuses the answer field', async () => {
      const { el } = await setup(ticket({ plan, planApprovedMs: 5, planChange: change, state: 'blocked', blockedKind: 'ask', blockedDetail: 'Plan change' }));
      click(btn(el, 'Reply'));
      expect(document.activeElement).toBe(el.querySelector('textarea.answer'));
    });

    it('a refused change approval shows why', async () => {
      const { f, el, api } = await setup(ticket({ plan, planApprovedMs: 5, planChange: change, state: 'blocked', blockedKind: 'ask', blockedDetail: 'Plan change' }));
      (api as any).ticketPlanChangeApprove = vi.fn(async () => { throw new Error('no open change'); });
      click(btn(el, 'Approve change'));
      await flush(f);
      expect(el.querySelector('[role=alert]')?.textContent).toContain('no open change');
    });

    it('the change card shows only while the ticket is blocked on an ask', async () => {
      const { el } = await setup(ticket({ plan, planApprovedMs: 5, planChange: change }));
      expect(el.querySelector('hmx-plan-steps')).not.toBeNull();
      expect(el.querySelector('.hmx-plan-change')).toBeNull();
    });
  });

});

describe('TicketDrawerComponent checks queue', () => {
  it('says where the checks stand and for how long', async () => {
    for (const [state, holder, words, dot] of [['waiting', 'T-54', 'Waiting to run checks · after T-54 · 2:10', 'limited'], ['waiting', undefined, 'Waiting to run checks · 2:10', 'limited'], ['running', undefined, 'Running checks · 2:10', 'checks']] as const) {
      const { el } = await setup(ticket({ subStatus: 'running checks', checks: { state, holder, sinceMs: Date.now() - 130_000 } }));
      const bar = el.querySelector('hmx-ticket-bar')!;
      expect(bar.querySelector('.st')!.textContent).toContain(words);
      expect(bar.querySelector('.dot')!.getAttribute('data-status')).toBe(dot);
      el.remove();
      TestBed.resetTestingModule();
    }
  });

  it('gives both states while it is checked and reviewed', async () => {
    const checks = { state: 'running' as const, sinceMs: Date.now() - 130_000 };
    const { el } = await setup(ticket({ state: 'review', subStatus: 'checking and reviewing', checks }));
    expect(el.querySelector('hmx-ticket-bar .st')!.textContent).toContain('Reviewing · checks running · 2:10');
  });

  it('says it waits to run checks', async () => {
    const { el } = await setup(ticket({ subStatus: 'running checks', checksQueued: true }));
    expect(el.querySelector('hmx-ticket-bar')!.textContent).toContain('Waiting to run checks');
  });
});

describe('eventLine for Proof', () => {
  const line = (kind: string, payload: unknown) => eventLine({ id: 1, ms: 0, kind, payload });
  it('says why checks before a merge were skipped', () => {
    expect(line('checks_skipped', { reason: 'docs only' })).toEqual({ label: 'Checks skipped', detail: 'docs only' });
    expect(line('checks_skipped', {})).toEqual({ label: 'Checks skipped', detail: '' });
  });

  it('names each Proof event', () => {
    expect(line('proof_pass', { outcome: 'partly' }).label).toBe('Proof: not fully proved');
    expect(line('proof_held', { why: 'w' })).toEqual({ label: 'Proof: waits for you', detail: 'w' });
    expect(line('proof_send_back', { notes: 'n', round: 1, max_rounds: 2 }).label).toBe('Proof sent back (round 1/2)');
    expect(line('proof_gave_up', { notes: 'n' }).label).toBe('Proof gave up: round limit reached');
    expect(line('proof_failed', { error: 'e' })).toEqual({ label: 'Proof couldn’t run', detail: 'e' });
    expect(line('approve', { without_proof: true }).label).toBe('Approved without proof');
  });

  it('puts all but Start in the more group', async () => {
    const texts = (el: HTMLElement) => [...el.querySelectorAll('hmx-ticket-bar .items button')].map((b) => b.textContent!.trim());
    const running = await setup(ticket());
    expect(texts(running.el)).toEqual(['Copy debug report', 'Reset', 'Delete']);
    TestBed.resetTestingModule();
    const { el } = await setup(ticket({ state: 'backlog', proposed: true, agentId: null, branch: null }));
    expect(texts(el)).toEqual(['Mark ready', 'Edit', 'Delete']);
    expect(btn(el, 'Start')!.closest('.acts')).not.toBeNull();
    expect(btn(el, 'Start')!.closest('.items')).toBeNull();
  });

  it('leads the details with the title for a narrow page', async () => {
    const { el, f } = await setup(ticket());
    const title = el.querySelector('.page .rail > .rtitle')!;
    expect(title.textContent).toBe('Fix it');
    expect(el.querySelector('.rail')!.firstElementChild).toBe(title);
    btn(el, 'Delete')!.click();
    f.detectChanges();
    expect(el.querySelector('hmx-confirm-dialog')).not.toBeNull();
    expect(el.querySelector('.page hmx-confirm-dialog')).toBeNull();
  });
});

describe('TicketDrawerComponent model pick', () => {
  const modelPick = { tier: 'stronger', by: 'planner', reason: 'Restarts.', base: 'claude-sonnet-5-5', stronger: 'claude-opus-5-5' } as const;
  const plan = [{ n: 1, title: 'a', files: [], newFiles: [], change: '', check: '', sub: null, status: 'todo' as const, note: '' }];
  const startsOn = (el: HTMLElement) => [...el.querySelectorAll('section')].find((s) => s.querySelector('h3')?.textContent === 'Starts on');
  afterEach(() => document.body.replaceChildren());

  it('shows Starts on for a planned ticket that has not started', async () => {
    const { el } = await setup(ticket({ state: 'backlog', plan, modelPick }));
    expect(startsOn(el)?.textContent).toContain('Restarts.');
  });

  it('has no Starts on once started', async () => {
    const { el } = await setup(ticket({ state: 'in_progress', plan, modelPick: null }));
    expect(startsOn(el)).toBeUndefined();
  });

  it('says in the history which model it started on and why', () => {
    const line = (kind: string, payload: unknown) => eventLine(ev(1, kind, payload));
    const started = (by: string, reason = '', model: string | null = 'claude-x-1') => line('model_started', { model, tier: 'base', by, reason });
    expect(started('planner', 'Small.')).toEqual({ label: 'Started on claude-x-1', detail: 'Picked by the planner: Small.' });
    expect(started('owner').detail).toBe('Picked by you');
    expect(started('default').detail).toBe('Base model: no pick in the plan');
    expect(started('settings').detail).toBe("From the board's settings");
    expect(started('settings', '', null).label).toBe('Started on the default model');
    expect(line('model_picked', { tier: 'stronger', by: 'planner', reason: 'Restarts.' })).toEqual({ label: 'Model picked: stronger', detail: 'Restarts.' });
    expect(line('model_picked', { tier: 'base', by: 'owner', reason: '' })).toEqual({ label: 'Model picked: base', detail: 'Picked by you' });
  });
});
