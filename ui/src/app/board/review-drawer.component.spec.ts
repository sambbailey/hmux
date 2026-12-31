import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { FileChangeDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { ReviewDrawerComponent } from './review-drawer.component';

function ticket(over: Partial<TicketDto> = {}): TicketDto {
  return {
    id: 4, title: 'Fix it', description: '', acceptance: '', state: 'review', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 0, agentId: 'a1', branch: 'b', diffStat: [1, 1, 1], checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
}

const CHANGES: FileChangeDto[] = [
  { path: 'a.ts', status: 'M', old: 'one\ntwo', new: 'one\nthree' },
  { path: 'bin.png', status: 'A', old: null, new: null },
];

/** Let the mocked api promises resolve, then render. */
async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
}

async function setup(t: TicketDto, over: Record<string, unknown> = {}) {
  const detail: TicketDetailDto = {
    ticket: t,
    run: { agentId: 'a1', branch: 'b', worktreePath: '/w', baseSha: 's', startedMs: 0, endedMs: null, outcome: null, nudges: 0, checkFailures: 0, reviewedSha: 'abc' },
    checks: [{ command: 'npm test', exitCode: 0, timedOut: false, outputTail: 'ok', startedMs: 0, endedMs: 1 }],
    events: [{ id: 1, ms: 1, kind: 'submit', payload: { summary: 'Did the thing' } }],
  };
  const api = {
    ticketDetail: vi.fn(async () => detail),
    ticketChanges: vi.fn(async () => CHANGES),
    ticketCommits: vi.fn(async () => ({ baseShort: 'abc1234', uncommitted: null, commits: [
      { hash: 'c2393aaff', short: 'c2393aa', subject: 'T-4: Fix it', timeSecs: 0, files: 1, additions: 1, deletions: 1 },
    ] })),
    ticketApprove: vi.fn(async () => {}),
    ticketSendBack: vi.fn(async () => {}),
    ticketDelete: vi.fn(async () => {}),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(ReviewDrawerComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticket', t);
  const out = { closed: 0 };
  f.componentInstance.closed.subscribe(() => out.closed++);
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await flush(f);
  return { f, el: f.nativeElement as HTMLElement, api, out };
}

const btn = (el: HTMLElement, text: string) => [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === text) ?? null;
const settle = flush;

describe('ReviewDrawerComponent', () => {
  it('a sent-back ticket waiting for a slot says so and offers only Start now', async () => {
    const ticketStart = vi.fn(async () => null);
    const { el, f, out } = await setup(ticket({ subStatus: 'waiting for slot' }), { ticketStart });
    expect(el.textContent).toContain('Sent back, waiting for a slot');
    expect(btn(el, 'Send back')).toBeNull();
    expect(btn(el, 'Approve & merge')).toBeNull();
    expect(el.querySelector('textarea')).toBeNull();
    btn(el, 'Start now')!.click();
    await settle(f);
    expect(ticketStart).toHaveBeenCalledWith('w1', 4);
    expect(out.closed).toBe(1);
  });

  it('keeps the sent-back words for Review, not the answered ones', async () => {
    const { el } = await setup(ticket({ subStatus: 'waiting for slot' }));
    expect(el.textContent).not.toContain('Answered, waiting for a slot');
  });

  it('shows why the last merge failed', async () => {
    const { el } = await setup(ticket({ lastError: 'commit or stash in /r first' }));
    expect(el.querySelector('.merge-error')?.textContent).toContain('commit or stash in /r first');
    TestBed.resetTestingModule();
    expect((await setup(ticket())).el.querySelector('.merge-error')).toBeNull();
  });

  it('names a sub-task T-<epic>.<n> in its header', async () => {
    const { el } = await setup(ticket({ parentId: 1, subtaskIndex: 2 }));
    expect(el.querySelector('hmx-ticket-bar')!.textContent).toContain('T-1.2');
    expect(el.getAttribute('aria-label')).toBe('Review T-1.2');
  });

  it('lists the reviewer verdicts, notes and raised tickets', async () => {
    const detail: TicketDetailDto = {
      ticket: ticket(),
      run: null,
      checks: [],
      events: [
        { id: 1, ms: 1, kind: 'submit', payload: { summary: 'Did the thing' } },
        { id: 2, ms: 2, kind: 'review_send_back', payload: { notes: 'add a test', round: 1, max_rounds: 3 } },
        { id: 3, ms: 3, kind: 'review_raised', payload: { ticket: 9 } },
        { id: 4, ms: 4, kind: 'review_pass', payload: { summary: 'looks right', auto_merge: false } },
      ],
    };
    const { el } = await setup(ticket({ reviewVerdict: 'pass' }), { ticketDetail: vi.fn(async () => detail) });
    const items = [...el.querySelectorAll('.verdict')].map((n) => n.textContent!.replace(/\s+/g, ' ').trim());
    expect(items).toEqual([
      'Reviewer sent back (round 1/3)add a test',
      'Reviewer raised T-9',
      'Reviewer passedlooks right',
    ]);
  });

  it('shows no reviewer section when no reviewer ran', async () => {
    const { el } = await setup(ticket());
    expect(el.querySelector('.verdicts')).toBeNull();
  });

  it('locks approve and send back while the reviewer works', async () => {
    const { el } = await setup(ticket({ subStatus: 'reviewing', reviewRound: 0, reviewMaxRounds: 3 }));
    expect(el.textContent).toContain('Reviewing…. Approve')
    expect(el.textContent).not.toContain('round 1/4');
    expect((btn(el, 'Approve & merge') as HTMLButtonElement).disabled).toBe(true);
    expect((btn(el, 'Send back') as HTMLButtonElement).disabled).toBe(true);
    expect(btn(el, 'Delete')).toBeNull();
    TestBed.resetTestingModule();
    const idle = await setup(ticket());
    expect((btn(idle.el, 'Approve & merge') as HTMLButtonElement).disabled).toBe(false);
  });

  it('locks them while the checks run beside or after the review', async () => {
    for (const [subStatus, words] of [
      ['checking and reviewing', 'Reviewing while the checks run. Approve and send back unlock when both finish.'],
      ['running checks', 'Review passed. Approve and send back unlock when the checks finish.'],
    ]) {
      TestBed.resetTestingModule();
      const { el } = await setup(ticket({ subStatus }));
      expect(el.textContent).toContain(words);
      expect((btn(el, 'Approve & merge') as HTMLButtonElement).disabled).toBe(true);
      expect((btn(el, 'Send back') as HTMLButtonElement).disabled).toBe(true);
      el.remove();
    }
  });

  it('shows summary, check result, files and diffs', async () => {
    const { el } = await setup(ticket());
    expect(el.textContent).toContain('Did the thing');
    expect(el.textContent).toContain('Checks passed');
    expect(el.querySelectorAll('.file').length).toBe(2);
    expect(el.querySelector('hmx-file-diffs .row.add')?.textContent).toContain('three');
    expect(el.querySelector('hmx-file-diffs .row.del')?.textContent).toContain('two');
    expect(el.textContent).toContain('not shown');
  });

  it('says so when the agent gave no summary', async () => {
    const { el } = await setup(ticket(), {
      ticketDetail: vi.fn(async () => ({
        ticket: ticket(),
        run: null,
        checks: [],
        events: [{ id: 1, ms: 1, kind: 'submit', payload: { summary: '' } }],
      })),
    });
    expect(el.textContent).toContain('Agent summary');
    expect(el.textContent).toContain('No summary from the agent.');
  });

  it('shows the summary and checks while the diff still loads', async () => {
    let done!: (c: FileChangeDto[]) => void;
    const ticketChanges = vi.fn(() => new Promise<FileChangeDto[]>((r) => (done = r)));
    const { el, f } = await setup(ticket(), { ticketChanges });
    expect(el.querySelector('.summary')!.textContent).toContain('Did the thing');
    expect(el.querySelector('.check')).toBeTruthy();
    expect(el.textContent).toContain('Loading…');
    expect(el.querySelector('hmx-file-diffs')).toBeNull();
    done(CHANGES);
    await settle(f);
    expect(el.querySelector('hmx-file-diffs')).toBeTruthy();
    expect(el.textContent).not.toContain('Loading…');
  });

  it('does not claim there is no summary before the details load', async () => {
    const { el } = await setup(ticket(), { ticketDetail: vi.fn(() => new Promise(() => {})) });
    expect(el.querySelector('.summary')!.textContent).toBe('Loading…');
    expect(el.querySelector('hmx-file-diffs')).toBeTruthy();
  });

  it('since-last-review toggles request', async () => {
    const { f, el, api } = await setup(ticket());
    expect(api.ticketChanges).toHaveBeenLastCalledWith('w1', 4, false);
    (btn(el, 'Since last review') as HTMLElement).click();
    await settle(f);
    expect(api.ticketChanges).toHaveBeenLastCalledWith('w1', 4, true);
  });

  it('clean behind base still approves, with a quiet hint', async () => {
    const { el } = await setup(ticket({ behindBase: true, baseConflicts: [] }));
    expect(btn(el, 'Approve & merge')).not.toBeNull();
    expect(btn(el, 'Rebase first')).toBeNull();
    expect(el.textContent).toContain('merged in on approve');
  });

  it('conflicts with base: button becomes Rebase first, which sends back', async () => {
    const { f, el, api } = await setup(ticket({ behindBase: true, baseConflicts: ['a.ts'], baseBranch: 'master' }));
    expect(el.textContent).toContain('Conflicts with master: a.ts');
    expect(btn(el, 'Approve & merge')).toBeNull();
    (btn(el, 'Rebase first') as HTMLElement).click();
    await settle(f);
    expect(api.ticketSendBack).toHaveBeenCalledWith('w1', 4, 'Rebase onto the base branch and resubmit.');
  });

  it('send back requires notes', async () => {
    const { f, el, api } = await setup(ticket());
    const send = btn(el, 'Send back') as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    const ta = el.querySelector('textarea.notes') as HTMLTextAreaElement;
    ta.value = '  fix the typo ';
    ta.dispatchEvent(new Event('input'));
    f.detectChanges();
    expect(send.disabled).toBe(false);
    send.click();
    await settle(f);
    expect(api.ticketSendBack).toHaveBeenCalledWith('w1', 4, 'fix the typo');
  });

  it('approve error shown inline and drawer stays open', async () => {
    const { f, el, out } = await setup(ticket(), { ticketApprove: vi.fn(async () => { throw new Error('checkout is dirty'); }) });
    (btn(el, 'Approve & merge') as HTMLElement).click();
    await settle(f);
    expect(el.querySelector('.error')?.textContent).toContain('checkout is dirty');
    expect(out.closed).toBe(0);
  });

  it('approve success closes the drawer', async () => {
    const { f, el, api, out } = await setup(ticket());
    (btn(el, 'Approve & merge') as HTMLElement).click();
    await settle(f);
    expect(api.ticketApprove).toHaveBeenCalledWith('w1', 4);
    expect(out.closed).toBe(1);
  });

  it('delete confirms first, then deletes and closes', async () => {
    const { f, el, api, out } = await setup(ticket());
    (btn(el, 'Delete') as HTMLElement).click();
    f.detectChanges();
    expect(api.ticketDelete).not.toHaveBeenCalled();
    expect(el.textContent).toContain('Stops its agent and deletes its worktree and branch');
    expect(el.querySelector('hmx-confirm-dialog h2')?.textContent).toBe('Delete T-4?');
    (btn(el.querySelector('hmx-confirm-dialog') as HTMLElement, 'Cancel') as HTMLElement).click();
    f.detectChanges();
    expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    (btn(el, 'Delete') as HTMLElement).click();
    f.detectChanges();
    (btn(el.querySelector('hmx-confirm-dialog') as HTMLElement, 'Delete') as HTMLElement).click();
    await settle(f);
    expect(api.ticketDelete).toHaveBeenCalledWith('w1', 4);
    expect(out.closed).toBe(1);
  });

  it('no delete while merging', async () => {
    const { el } = await setup(ticket({ subStatus: 'merging' }));
    expect(btn(el, 'Delete')).toBeNull();
  });

  it('escape closes the drawer', async () => {
    const { el, out } = await setup(ticket());
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(out.closed).toBe(1);
  });

  it('changes load error hides loading', async () => {
    const { el } = await setup(ticket(), { ticketChanges: vi.fn(async () => { throw new Error('git failed'); }) });
    expect(el.querySelector('.error')?.textContent).toContain('git failed');
    expect(el.textContent).not.toContain('Loading');
  });

  it('is one view: no tabs, and the commit list opens under Changes without diffs', async () => {
    const { f, el } = await setup(ticket());
    expect(el.querySelector('[role="tab"]')).toBeNull();
    const btn = el.querySelector('.commits-btn') as HTMLButtonElement;
    expect(btn.textContent?.trim()).toBe('1 commit');
    expect(el.querySelector('hmx-ticket-commits')).toBeNull();
    btn.click();
    await flush(f);
    const list = el.querySelector('hmx-ticket-commits') as HTMLElement;
    expect(list.querySelector('.subject')?.textContent).toBe('T-4: Fix it');
    expect(list.querySelector('.c-toggle')).toBeNull();
    expect(list.querySelector('.files')).toBeNull();
  });

  it('sub-task approve label', async () => {
    const { el } = await setup(ticket({ parentId: 90, subtaskIndex: 1 }));
    const labels = [...el.querySelectorAll('hmx-ticket-bar .acts button')].map((b) => b.textContent?.trim());
    expect(labels).toContain('Approve');
    expect(labels).not.toContain('Approve & merge');
  });

  it('keeps Approve & merge for a plain ticket', async () => {
    const { el } = await setup(ticket());
    expect([...el.querySelectorAll('hmx-ticket-bar .acts button')].map((b) => b.textContent?.trim())).toContain('Approve & merge');
  });

  it('field rail lists Status, Branch, Changes and Checks; Approve sits in the top bar', async () => {
    const { el } = await setup(ticket({ branch: 'ticket/4', diffStat: [2, 31, 9] }));
    expect([...el.querySelectorAll('.rail .fk')].map((n) => n.textContent?.trim())).toEqual(['Status', 'Branch', 'Changes', 'Checks']);
    expect(btn(el.querySelector('hmx-ticket-bar .acts') as HTMLElement, 'Approve & merge')).toBeTruthy();
    expect(el.querySelector('.rail-actions, .hero .title')).toBeNull();
  });

  it('a ticket being proved can be approved without proof', async () => {
    const { el } = await setup(ticket({ subStatus: 'proving', proof: 'proving' }));
    expect((btn(el, 'Approve without proof') as HTMLButtonElement).disabled).toBe(false);
  });

  it('shows what Proof found, after the reviewer', async () => {
    const ticketProofGet = vi.fn(async () => ({ proofId: 1, sha: 'abcdef012', startedMs: 0, endedMs: 1000, round: 0, maxRounds: 2, outcome: 'nothing_to_run', reason: 'Only documents changed.', criteria: [], findings: [], notes: [] }));
    const { el, f } = await setup(ticket(), { ticketProofGet });
    await flush(f);
    expect(el.querySelector('hmx-proof-section')!.textContent).toContain('Only documents changed.');
  });

  it('keeps Send back and Approve & merge out of the more group', async () => {
    const texts = (el: HTMLElement, sel: string) => [...el.querySelectorAll(sel)].map((b) => b.textContent!.trim());
    const { el } = await setup(ticket());
    expect(texts(el, 'hmx-ticket-bar .items button')).toEqual(['Copy debug report', 'Open tab', 'Delete']);
    for (const name of ['Send back', 'Approve & merge']) {
      expect(btn(el, name)!.closest('.acts')).not.toBeNull();
      expect(btn(el, name)!.closest('.items')).toBeNull();
    }
    TestBed.resetTestingModule();
    const waiting = await setup(ticket({ subStatus: 'waiting for slot' }));
    expect(btn(waiting.el, 'Start now')!.closest('.acts')).not.toBeNull();
    expect(btn(waiting.el, 'Start now')!.closest('.items')).toBeNull();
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
