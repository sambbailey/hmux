import { Component, input } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AcpTabState, HmuxApi, TicketDetailDto, TicketDto, TicketEventDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { TicketDrawerComponent, eventLine } from './ticket-drawer.component';
import { PlanPanelComponent } from './plan-panel.component';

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
    click(btn(el, 'Open m.html'));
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
    for (const subStatus of ['running checks', 'merging']) {
      TestBed.resetTestingModule();
      const { el } = await setup(ticket({ subStatus }));
      expect(btn(el, 'Delete')).toBeNull();
    }
  });

  it('shows a merge waiting for the main checkout', async () => {
    expect(eventLine(ev(1, 'merge_waiting', { error: 'commit or stash your changes to a.txt' }))).toEqual({
      label: 'Waiting for main checkout', detail: 'commit or stash your changes to a.txt',
    });
    const { el } = await setup(ticket({ state: 'review', subStatus: 'waiting for main checkout' }));
    expect(el.textContent).toContain('Waiting for main checkout');
    expect(btn(el, 'Delete')).not.toBeNull();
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
    const waiting = () => ticket({ state: 'backlog', agentId: null, startsAfter: 3, waiting: true });

    it('shows "Starts after T-N" with a link that opens the parent', async () => {
      const { f, el } = await setup(waiting());
      const opened: number[] = [];
      f.componentInstance.openTicket.subscribe((n: number) => opened.push(n));
      expect(el.querySelector('.waiting')?.textContent).toContain('Starts after T-3');
      click(el.querySelector('.waiting .link') as HTMLElement);
      expect(opened).toEqual([3]);
    });

    it('Start now starts the ticket and the line disappears', async () => {
      const { f, el, api } = await setup(waiting());
      click(btn(el, 'Start now'));
      await flush(f);
      expect(api.ticketStart).toHaveBeenCalledWith('w1', 4);
      expect(el.querySelector('.waiting')).toBeNull();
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

    it('warns for a running epic, above the footer buttons', async () => {
      const on = await setup(epic({ state: 'in_progress', agentId: 'a1', subtaskIds: [3] }));
      on.f.componentRef.setInput('noCheckCommand', true);
      on.f.detectChanges();
      const line = on.el.querySelector('.no-check') as HTMLElement;
      expect(line).toBeTruthy();
      expect(line.nextElementSibling?.classList.contains('foot')).toBe(true);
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
  describe('quick look', () => {
    const key = (el: HTMLElement, key: string, init: KeyboardEventInit = {}) =>
      el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init }));

    it('the header is a field row: id chip, title, state and its place in the board; arrows step', async () => {
      const { f, el } = await setup(ticket({ title: 'Fix it' }));
      f.componentRef.setInput('position', { index: 2, total: 9 });
      f.detectChanges();
      const steps: number[] = [];
      f.componentInstance.step.subscribe((d: number) => steps.push(d));
      expect(el.querySelector('.head .q-title')?.textContent?.trim()).toBe('Fix it');
      expect(el.querySelector('.head .q-state')?.textContent?.replace(/\s+/g, ' ').trim()).toContain('3 of 9');
      expect(el.querySelector('hmx-ticket-nav')).toBeNull();
      key(el, 'ArrowLeft');
      key(el, 'ArrowRight');
      expect(steps).toEqual([-1, 1]);
    });

    it('cmd-enter emits popOut with the ticket id', async () => {
      const { f, el } = await setup(ticket({ id: 42 }));
      const out: number[] = [];
      f.componentInstance.popOut.subscribe((id: number) => out.push(id));
      key(el, 'Enter', { metaKey: true });
      expect(out).toEqual([42]);
    });

    it('actions are rows: the first is highlighted, arrows move it, enter runs it, E edits, cmd-backspace asks to delete', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      await flush(f);
      const active = () => el.querySelector('.rail-actions .btn.active')?.textContent?.trim();
      expect(active()).toBe('Start');
      key(el, 'ArrowDown');
      f.detectChanges();
      expect(active()).toBe('Plan with AI');
      key(el, 'ArrowUp');
      f.detectChanges();
      expect(active()).toBe('Start');
      key(el, 'Enter');
      await flush(f);
      expect(api.ticketStart).toHaveBeenCalledWith('w1', 4);
      key(el, 'e');
      f.detectChanges();
      expect(el.querySelector('.edit-title')).toBeTruthy();
      el.focus();
      key(el, 'Backspace', { metaKey: true });
      f.detectChanges();
      expect(el.querySelector('hmx-confirm-dialog')).toBeTruthy();
    });

    it('arrow keys typed in a text field move the caret, not the ticket', async () => {
      const { f, el } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Which?' }));
      const steps: number[] = [];
      f.componentInstance.step.subscribe((d: number) => steps.push(d));
      el.querySelector('textarea.answer')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
      el.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
      expect(steps).toEqual([1]);
    });

    it('page layout drops the key hints and the prev / next buttons', async () => {
      const { f, el } = await setup(ticket());
      f.componentRef.setInput('layout', 'page');
      f.detectChanges();
      expect(el.querySelector('.hints')).toBeNull();
      expect(el.querySelector('button[aria-label="Next ticket"]')).toBeNull();
      expect(el.querySelector('button[aria-label="Open in tab"]')).toBeNull();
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

    it('leaves out rows with nothing to show', async () => {
      const { el } = await setup(ticket({ state: 'backlog', branch: null, agentId: null }));
      expect(labels(el)).toEqual(['Status']);
    });

    it('the action buttons sit in the rail', async () => {
      const { el } = await setup(ticket({ state: 'backlog', branch: null, agentId: null }));
      expect(el.querySelector('.rail .rail-actions')?.textContent).toContain('Start');
      expect(el.querySelector('.main')?.textContent).not.toContain('Start');
    });
  });

  it('Esc and cmd-enter typed in a text field neither close nor pop out', async () => {
    const { f, el, out } = await setup(ticket({ state: 'blocked', blockedKind: 'ask', blockedDetail: 'Which?' }));
    const popped: number[] = [];
    f.componentInstance.popOut.subscribe((id: number) => popped.push(id));
    const ta = el.querySelector('textarea.answer')!;
    ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true }));
    expect(out.closed).toBe(0);
    expect(popped).toEqual([]);
  });

  it('a Backlog ticket with no description says so in one quiet line', async () => {
    const { el } = await setup(ticket({ state: 'backlog', description: '', agentId: null, branch: null }));
    expect(el.querySelector('.desc-empty')?.textContent?.trim()).toBe('No description yet.');
    TestBed.resetTestingModule();
    const started = await setup(ticket({ description: '' }));
    expect(started.el.querySelector('.desc-empty')).toBeNull();
  });

  describe('plan with AI', () => {
    @Component({ selector: 'hmx-plan-panel', template: '' })
    class StubPanel {
      workspaceId = input('');
      ticket = input<TicketDto | null>(null);
      agentId = input('');
      events = input<TicketEventDto[]>([]);
    }
    beforeEach(() => {
      TestBed.overrideComponent(TicketDrawerComponent, { remove: { imports: [PlanPanelComponent] }, add: { imports: [StubPanel] } });
    });
    const planBtn = (el: HTMLElement) => el.querySelector('.plan-row') as HTMLButtonElement | undefined;

    it('a Backlog ticket offers Plan with AI; pressing it opens the planner beside the ticket', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      (api as any).ticketPlanOpen = vi.fn(async () => 'pl');
      click(planBtn(el)!);
      await flush(f);
      expect((api as any).ticketPlanOpen).toHaveBeenCalledWith('w1', 4);
      expect(el.getAttribute('data-plan')).toBe('open');
      expect(el.querySelector('hmx-plan-panel')).toBeTruthy();
      click(planBtn(el)!);
      await flush(f);
      expect(el.getAttribute('data-plan')).toBeNull();
    });

    it('cmd-J toggles it, but not while typing', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      (api as any).ticketPlanOpen = vi.fn(async () => 'pl');
      el.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', code: 'KeyJ', metaKey: true, bubbles: true }));
      await flush(f);
      expect(el.getAttribute('data-plan')).toBe('open');
      click(btn(el, 'Edit'));
      f.detectChanges();
      el.querySelector('textarea')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', code: 'KeyJ', metaKey: true, bubbles: true }));
      await flush(f);
      expect(el.getAttribute('data-plan')).toBe('open');
    });

    it('pressing cmd-J twice quickly opens one planner', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      let done!: (v: string) => void;
      (api as any).ticketPlanOpen = vi.fn(() => new Promise<string>((r) => (done = r)));
      const j = () => el.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', code: 'KeyJ', metaKey: true, bubbles: true }));
      j();
      j();
      done('pl');
      await flush(f);
      expect((api as any).ticketPlanOpen).toHaveBeenCalledTimes(1);
    });

    it('a planned ticket reopens with its chat open, until the owner hides it', async () => {
      const t = ticket({ state: 'backlog', agentId: null, branch: null });
      const first = await setup(t, { planAgent: 'pl' } as any);
      (first.api as any).ticketPlanOpen = vi.fn(async () => 'pl');
      await flush(first.f);
      expect(first.el.getAttribute('data-plan')).toBe('open');
      expect((first.api as any).ticketPlanOpen).not.toHaveBeenCalled();
      // Hide it, then open the ticket again: it stays hidden.
      click(planBtn(first.el)!);
      await flush(first.f);
      expect(first.el.getAttribute('data-plan')).toBeNull();
      first.f.destroy();
      const again = TestBed.createComponent(TicketDrawerComponent);
      again.componentRef.setInput('workspaceId', 'w1');
      again.componentRef.setInput('ticket', t);
      again.detectChanges();
      await flush(again);
      expect((again.nativeElement as HTMLElement).getAttribute('data-plan')).toBeNull();
    });

    it('while planning, the plan row says so', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      (api as any).ticketPlanOpen = vi.fn(async () => 'pl');
      click(planBtn(el)!);
      await flush(f);
      expect(planBtn(el)!.getAttribute('aria-pressed')).toBe('true');
      expect(planBtn(el)!.textContent?.trim()).toBe('Hide planning chat');
    });

    it('a started ticket with no planning chat has no button', async () => {
      const { el } = await setup(ticket());
      expect(planBtn(el)).toBeFalsy();
    });

    it('a started ticket that was planned shows its chat, read-only, without opening a new one', async () => {
      const { f, el, api } = await setup(ticket(), { planAgent: 'pl' } as any);
      (api as any).ticketPlanOpen = vi.fn(async () => 'nope');
      await flush(f);
      expect((api as any).ticketPlanOpen).not.toHaveBeenCalled();
      expect(el.querySelector('hmx-plan-panel')).toBeTruthy();
    });

    it('openPlan opens the panel on arrival', async () => {
      const { f, el, api } = await setup(ticket({ state: 'backlog', agentId: null, branch: null }));
      (api as any).ticketPlanOpen = vi.fn(async () => 'pl');
      f.componentRef.setInput('openPlan', true);
      await flush(f);
      expect(el.getAttribute('data-plan')).toBe('open');
    });
  });
  @Component({ selector: 'hmx-plan-panel', template: '' })
  class StubPlan {
    workspaceId = input('');
    ticket = input<TicketDto | null>(null);
    agentId = input('');
    events = input<TicketEventDto[]>([]);
  }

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

    it('a Backlog ticket leaves its plan to the planning panel', async () => {
      expect((await setup(ticket({ state: 'backlog', plan, agentId: null, branch: null }))).el.querySelector('hmx-plan-steps')).toBeNull();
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

  describe('planned Backlog ticket', () => {
    const plan: TicketDto['plan'] = [{ n: 1, title: 'Do it', files: ['a.rs'], newFiles: [], check: '', sub: null, status: 'todo', note: '' }] as any;
    const planned = (over: Partial<TicketDto> = {}) => ticket({ state: 'backlog', agentId: null, branch: null, design: 'The design', plan, ...over });
    const startBtn = (el: HTMLElement) => el.querySelector('[data-row=start]') as HTMLButtonElement;

    it('Start becomes Approve plan and start, which approves instead of starting', async () => {
      const { f, el, api } = await setup(planned());
      expect(startBtn(el).textContent?.trim()).toBe('Approve plan and start');
      click(startBtn(el));
      await flush(f);
      expect((api as any).ticketPlanApprove).toHaveBeenCalledWith('w1', 4);
      expect(api.ticketStart).not.toHaveBeenCalled();
    });

    it('Approve plan and start is disabled while the planner is running', async () => {
      TestBed.overrideComponent(TicketDrawerComponent, { remove: { imports: [PlanPanelComponent] }, add: { imports: [StubPlan] } });
      const { f, el, api } = await setup(planned(), { planAgent: 'pl1' });
      const store = TestBed.inject(WorkspaceStore);
      store.workspaces.set([{ id: 'w1', agents: [{ id: 'pl1', name: 'Plan T-4', status: 'running', kind: 'acp', planOf: 'T-4' }] }] as never);
      await flush(f);
      expect(startBtn(el).disabled).toBe(true);
      click(startBtn(el));
      await flush(f);
      expect((api as any).ticketPlanApprove).not.toHaveBeenCalled();
      store.workspaces.set([{ id: 'w1', agents: [{ id: 'pl1', name: 'Plan T-4', status: 'idle', kind: 'acp', planOf: 'T-4' }] }] as never);
      await flush(f);
      expect(startBtn(el).disabled).toBe(false);
    });

    it('a queue message is shown as a status, not an error', async () => {
      const { f, el, api } = await setup(planned());
      (api as any).ticketPlanApprove = vi.fn(async () => 'Waiting for a free slot');
      click(startBtn(el));
      await flush(f);
      expect(el.querySelector('[role=status]')?.textContent).toContain('Waiting for a free slot');
      expect(el.querySelector('[role=alert]')).toBeNull();
    });

    it('a parked planned ticket has no Mark ready: only approving starts it', async () => {
      const { el } = await setup(planned({ proposed: true }));
      expect(el.querySelector('[data-row=ready]')).toBeNull();
    });

    it('an unplanned parked ticket still has Mark ready', async () => {
      const { el } = await setup(planned({ proposed: true, plan: [] }));
      expect(el.querySelector('[data-row=ready]')).not.toBeNull();
    });

    it('a ticket without a plan still has plain Start', async () => {
      const { el } = await setup(planned({ plan: [] }));
      expect(startBtn(el).textContent?.trim()).toBe('Start');
    });

    it('backlog_drawer_shows_approve: with the planner open the plan card replaces the description column', async () => {
      TestBed.overrideComponent(TicketDrawerComponent, { remove: { imports: [PlanPanelComponent] }, add: { imports: [StubPlan] } });
      const { f, el, api } = await setup(planned(), { planAgent: 'pl' } as any);
      await flush(f);
      expect(el.getAttribute('data-plan')).toBe('open');
      const card = el.querySelector('hmx-plan-card')!;
      expect(card.querySelector('.t-title')?.textContent).toContain('Fix it');
      expect(card.querySelector('hmx-plan-steps')).toBeTruthy();
      expect(el.querySelector('.desc')).toBeNull();
      expect(el.querySelector('.sec-title')).toBeNull();
      click(card.querySelector('.approve'));
      await flush(f);
      expect((api as any).ticketPlanApprove).toHaveBeenCalledWith('w1', 4);
    });

    it('a refused approval shows why in the card', async () => {
      TestBed.overrideComponent(TicketDrawerComponent, { remove: { imports: [PlanPanelComponent] }, add: { imports: [StubPlan] } });
      const { f, el, api } = await setup(planned(), { planAgent: 'pl' } as any);
      (api as any).ticketPlanApprove = vi.fn(async () => { throw new Error('T-4 has no design yet'); });
      await flush(f);
      click(el.querySelector('hmx-plan-card .approve'));
      await flush(f);
      expect(el.querySelector('hmx-plan-card [role=alert]')?.textContent).toContain('no design yet');
    });
  });
});
