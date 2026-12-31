import { TestBed } from '@angular/core/testing';
import { TicketDto } from '../api.service';
import { TicketCardComponent, ticketDot } from './ticket-card.component';

function render(over: Partial<TicketDto>, now = 100_000, agentSinceMs: number | null = null, planning = false) {
  const t: TicketDto = {
    id: 3, title: 'Fix it', description: '', acceptance: '', state: 'in_progress', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 40_000, agentId: 'a1', branch: 'b', diffStat: null, checksFailing: false, retries: 0, design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
  };
  const f = TestBed.createComponent(TicketCardComponent);
  f.componentRef.setInput('ticket', t);
  f.componentRef.setInput('now', now);
  f.componentRef.setInput('maxRetries', 3);
  f.componentRef.setInput('agentSinceMs', agentSinceMs);
  if (planning) f.componentRef.setInput('planning', true);
  f.detectChanges();
  return f.nativeElement as HTMLElement;
}

/** One entry of `waitsFor`. */
const wait = (label: string, done = false, problem: string | null = null) => ({ label, ticketId: null, status: '', done, problem });

describe('ticketDot', () => {
  it('is not done for a sub-task waiting on its lead', () => {
    expect(ticketDot({ state: 'review', subStatus: 'ready to merge' })).toBe('idle');
    expect(ticketDot({ state: 'review', subStatus: 'conflict' })).toBe('idle');
    expect(ticketDot({ state: 'review', subStatus: 'waiting for main checkout' })).toBe('idle');
    expect(ticketDot({ state: 'review', subStatus: null })).toBe('done');
    expect(ticketDot({ state: 'review' })).toBe('done');
    expect(ticketDot({ state: 'done', subStatus: null })).toBe('done');
  });
});

describe('TicketCardComponent', () => {
  const at = new Date(2026, 11, 26, 16, 10).getTime();
  const soon = at - 3_600_000;

  it('a ticket whose agent waits for the usage limit says until when', () => {
    const f = TestBed.createComponent(TicketCardComponent);
    f.componentRef.setInput('ticket', { id: 3, title: 'x', state: 'in_progress', progress: 'writing tests', updatedMs: 0, retries: 0 } as TicketDto);
    f.componentRef.setInput('now', soon);
    f.componentRef.setInput('agentLimitMs', at);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.line')?.textContent).toBe('Waiting for limit · 16:10');
    expect(el.querySelector('.dot')?.getAttribute('data-status')).toBe('limited');
  });

  it('a held Backlog ticket says until when, with the weekday when far off', () => {
    const line = (now: number) => render({ state: 'backlog', agentId: null, limitedUntil: at / 1000 }, now).querySelector('.line')?.textContent;
    expect(line(soon)).toBe('Waiting for limit · 16:10');
    expect(line(at - 3 * 86_400_000)).toBe('Waiting for limit · Sat 16:10');
  });

  it('a start that failed says why, in red, with the whole reason as its title', () => {
    const detail = 'setup failed: npm ERR! missing script\nnpm ci';
    const line = render({ state: 'backlog', agentId: null, blockedKind: 'start', blockedDetail: detail }).querySelector('.line');
    expect(line?.textContent).toBe('Couldn’t start: npm ci');
    expect(line?.getAttribute('data-kind')).toBe('err');
    expect(line?.getAttribute('title')).toBe(detail);
  });

  it('a start that failed on a full disk waits for disk space, plainly', () => {
    const detail = 'git worktree failed: No space left on device';
    const line = render({ state: 'backlog', agentId: null, blockedKind: 'disk', blockedDetail: detail }).querySelector('.line');
    expect(line?.textContent).toBe('Waiting for disk space');
    expect(line?.getAttribute('data-kind')).toBe('plain');
    expect(line?.getAttribute('title')).toBe(detail);
  });

  it('a Backlog ticket held by a low disk says so, plainly', () => {
    const el = render({ state: 'backlog', agentId: null, waitingForDisk: true });
    expect(el.querySelector('.line')?.textContent).toBe('Waiting for disk space');
    expect(el.querySelector('.line')?.className).not.toContain('err');
    expect(render({ state: 'backlog', agentId: null }).textContent).not.toContain('disk');
  });

  it('says nothing about the limit otherwise', () => {
    expect(render({ progress: 'writing tests' }).textContent).not.toContain('limit');
  });

  it('shows id, title, progress and elapsed while running', () => {
    const el = render({ progress: 'writing tests', diffStat: [2, 10, 3] });
    expect(el.textContent).toContain('T-3');
    expect(el.textContent).toContain('Fix it');
    expect(el.textContent).toContain('writing tests');
    expect(el.querySelector('.meta')?.textContent).toBe('1:00');
  });

  it('times from the agent status change, like its tab, not the last ticket update', () => {
    // Agent has been running 7:20; the ticket was touched (progress, diff) 1:56 ago.
    const el = render({ updatedMs: 200_000 - 116_000 }, 200_000, 200_000 - 440_000);
    expect(el.querySelector('.time')?.textContent).toBe('7:20');
  });

  it('shows the diff stat in place of the timer on a review card', () => {
    const el = render({ state: 'review', diffStat: [2, 10, 3] });
    const meta = el.querySelector('.meta.diff')!.textContent!;
    expect(meta).toContain('2 files');
    expect(meta).toContain('+10');
    expect(meta).toContain('−3');
  });

  it('gives a problem the whole line, without the diff stat', () => {
    expect(render({ state: 'review', checksFailing: true, diffStat: [2, 10, 3] }).querySelector('.diff')).toBeNull();
  });

  it('collapses problems into one line', () => {
    const el = render({ state: 'review', baseConflicts: ['a.ts'], baseBranch: 'master', checksFailing: true, retries: 2 });
    const line = el.querySelector('.line[data-kind="err"]') as HTMLElement;
    expect(line.textContent?.trim()).toBe('Checks failing · conflicts with master · retry 2/3');
    expect(line.title).toContain('a.ts');
    expect(el.querySelectorAll('.line').length).toBe(1);
  });

  it('shows provenance quietly when nothing else needs saying', () => {
    expect(render({ state: 'backlog', proposed: true, createdByLabel: 'T-1' }).querySelector('.line')?.textContent).toBe('From T-1 · draft');
    expect(render({ state: 'backlog', proposed: true }).querySelector('.line')?.textContent).toBe('Draft');
    expect(render({ state: 'backlog' }).querySelector('.line')).toBeNull();
  });

  it('shows Reviewing… with the round while a reviewer works', () => {
    const el = render({ state: 'review', subStatus: 'reviewing', reviewRound: 1, reviewMaxRounds: 3, diffStat: [1, 2, 3] });
    expect(el.querySelector('.line[data-kind="reviewing"]')?.textContent?.trim()).toBe('Reviewing… round 2/4');
    expect(render({ state: 'review', subStatus: 'reviewing' }).querySelector('.line[data-kind="reviewing"]')?.textContent?.trim()).toBe('Reviewing…');
    expect(render({ state: 'review', subStatus: 'reviewing', reviewRound: 0, reviewMaxRounds: 3 }).querySelector('.line[data-kind="reviewing"]')?.textContent?.trim()).toBe('Reviewing…');
    expect(render({ state: 'review', subStatus: null }).querySelector('.line[data-kind="reviewing"]')).toBeNull();
  });

  it('shows the review queue position while waiting for a reviewer', () => {
    const el = render({ state: 'review', subStatus: 'reviewing', reviewQueuePosition: 2 });
    expect(el.querySelector('.line[data-kind="reviewing"]')?.textContent?.trim()).toBe('In review queue · #2');
    expect(render({ state: 'review', subStatus: 'reviewing', reviewQueuePosition: null }).textContent).not.toContain('queue');
  });

  it('badges how the reviewer ended in Review, and where a ticket came from', () => {
    expect(render({ state: 'review', reviewVerdict: 'pass' }).querySelector('.line')?.textContent).toBe('Reviewer passed');
    expect(render({ state: 'review', reviewVerdict: 'gave_up' }).querySelector('.line')?.textContent).toBe('Reviewer gave up');
    expect(render({ state: 'review', reviewVerdict: 'failed' }).querySelector('.line')?.textContent).toBe('Reviewer failed');
    expect(render({ state: 'backlog', proposed: true, createdByLabel: 'review of T-5' }).querySelector('.line')?.textContent).toBe('From review of T-5 · draft');
    expect(render({ state: 'review' }).querySelector('.line')?.textContent).toBe('Ready for review');
    expect(render({ state: 'review', reviewVerdict: 'pass' }).querySelector('.tick')).not.toBeNull();
    expect(render({ state: 'review', reviewVerdict: 'gave_up' }).querySelector('.tick')).toBeNull();
  });

  it('shows "After T-N" while waiting and nothing otherwise', () => {
    expect(render({ state: 'backlog', startsAfter: 3, waiting: true }).querySelector('.line')?.textContent).toBe('After T-3');
    expect(render({ state: 'backlog', startsAfter: 3, waiting: false }).querySelector('.line')).toBeNull();
  });

  const after = (waitsFor: ReturnType<typeof wait>[]) =>
    render({ state: 'backlog', waiting: true, waitsFor }).querySelector('.line')!;

  it('names one, two and three waits on one line, with the whole text on hover', () => {
    for (const [labels, words] of [
      [['T-1.1'], 'After T-1.1'],
      [['T-37', 'planning-page'], 'After T-37 and planning-page'],
      [['T-37', 'T-38', 'side'], 'After T-37, T-38 and side'],
    ] as const) {
      const line = after(labels.map((l) => wait(l)));
      expect(line.textContent).toBe(words);
      expect(line.getAttribute('title')).toBe(words);
      TestBed.resetTestingModule();
    }
  });

  it('names what is finished after what is still open', () => {
    expect(after([wait('T-37', true), wait('planning-page')]).textContent).toBe('After planning-page · T-37 finished');
  });

  it('turns amber with the reason when a waited-for branch is gone', () => {
    const why = 'side was deleted without being merged into master.';
    const el = render({ state: 'backlog', waiting: true, waitsFor: [wait('side', false, why)] });
    expect(el.classList).toContain('blocked');
    expect(el.querySelector('.ask')?.textContent).toBe(why);
    expect(el.querySelector('.line[data-kind="needs"]')?.textContent).toBe('Needs you');
    expect(el.querySelector('.dot')?.getAttribute('data-status')).toBe('needs_you');
  });

  it('shows no problem line for a clean behind-base ticket', () => {
    expect(render({ behindBase: true, baseConflicts: [] }).querySelector('.line[data-kind="err"]')).toBeNull();
  });

  it('shows whether the rebase message reached the agent of a conflicting in-progress ticket', () => {
    const base = { state: 'in_progress' as const, baseConflicts: ['a.ts'], baseBranch: 'master' };
    expect(render({ ...base, rebaseStatus: 'queued' }).querySelector('.line[data-kind="err"]')?.textContent).toContain('rebase message queued');
    expect(render({ ...base, rebaseStatus: 'sent' }).querySelector('.line[data-kind="err"]')?.textContent).toContain('rebase message sent');
    expect(render({ ...base }).querySelector('.line[data-kind="err"]')?.textContent).not.toContain('rebase message');
  });

  it('shows the merge error on a review card', () => {
    const el = render({ state: 'review', lastError: 'commit or stash in /r first' });
    expect(el.querySelector('.line[data-kind="err"]')?.textContent).toContain('commit or stash in /r first');
    expect(render({ state: 'review' }).querySelector('.line[data-kind="err"]')).toBeNull();
  });

  it('marks blocked tickets with an amber dot and a needs-you line', () => {
    const el = render({ state: 'blocked', blockedDetail: 'which base?' });
    expect(el.querySelector('.dot')!.getAttribute('data-status')).toBe('needs_you');
    expect(el.classList).toContain('blocked');
    expect(el.querySelector('.ask')?.textContent).toBe('which base?');
    expect(el.querySelector('.line')?.textContent).toBe('Needs you');
    expect(el.querySelector('.time')?.textContent).toBe('1:00');
  });

  it('only running and blocked tickets get a dot', () => {
    expect(render({ state: 'in_progress' }).querySelector('.dot')!.getAttribute('data-status')).toBe('running');
    expect(render({ state: 'review' }).querySelector('.dot')).toBeNull();
    expect(render({ state: 'backlog' }).querySelector('.dot')).toBeNull();
  });

  it('shows the completed-in time on a done ticket', () => {
    const el = render({ state: 'done', activeMs: 72 * 60_000 });
    expect(el.querySelector('.completed')?.textContent).toBe('1h 12m');
    expect((el.querySelector('.completed') as HTMLElement).title).toBe('Completed in 1h 12m');
  });

  it('hides the completed-in time when not done or no time recorded', () => {
    expect(render({ state: 'review', activeMs: 60_000 }).querySelector('.completed')).toBeNull();
    expect(render({ state: 'done', activeMs: null }).querySelector('.completed')).toBeNull();
    expect(render({ state: 'done' }).querySelector('.completed')).toBeNull();
  });

  it('shows EPIC tag and merged count', () => {
    const el = render({ kind: 'epic', subtaskIds: [1, 2, 3, 4, 5], subtasksMerged: 3 });
    expect(el.querySelector('.hmx-tag')?.textContent?.trim()).toBe('EPIC');
    expect(el.querySelector('.line')?.textContent).toBe('3 of 5 merged');
    expect((el.querySelector('.bar i') as HTMLElement).style.width).toBe('60%');
    expect(render({ kind: 'epic', subtaskIds: [1, 2], subtasksMerged: 1, progress: 'merging' }).querySelector('.line')?.textContent).toBe('1 of 2 merged · merging');
    expect(el.querySelector('.id')?.textContent).toBe('T-3');
  });

  it('shows Integrating · lead on an epic whose lead integrates', () => {
    for (const subStatus of ['integrating']) {
      const el = render({ kind: 'epic', state: 'in_progress', subStatus });
      expect(el.textContent).toContain('Integrating · lead');
    }
    expect(render({ kind: 'epic', state: 'in_progress', subStatus: null }).textContent).not.toContain('Integrating');
  });

  it('puts the title first, then who has it and the id', () => {
    const el = render({});
    expect(el.firstElementChild!.className).toBe('title');
    expect(el.children[1].textContent).toContain('T-3');
    expect(el.querySelector('.bar')).toBeNull();
  });

  it('names who has the ticket', () => {
    const who = (over: Partial<TicketDto>) => render(over).querySelector('.who')?.textContent;
    expect(who({})).toBe('Claude');
    expect(who({ kind: 'epic' })).toBe('Lead');
    expect(who({ state: 'review', subStatus: 'reviewing' })).toBe('Reviewer');
    expect(who({ state: 'review', subStatus: 'reviewing', reviewQueuePosition: 1 })).toBe('Claude');
    expect(who({ state: 'backlog', agentId: null })).toBe('Not started');
    expect(who({ state: 'done', agentId: null })).toBe('No agent');
  });

  it('says Running without progress, and Merged when done', () => {
    expect(render({}).querySelector('.line')?.textContent).toBe('Running');
    const done = render({ state: 'done', retries: 1 });
    expect(done.querySelector('.line')?.textContent).toBe('Merged');
    expect(done.querySelector('.tick')).not.toBeNull();
  });

  it('labels sub-task T-90.1', () => {
    const el = render({ id: 7, parentId: 90, subtaskIndex: 1 });
    expect(el.querySelector('.id')?.textContent).toBe('T-90.1');
    expect(el.querySelector('.hmx-tag')).toBeNull();
  });

  it('shows ready to merge line', () => {
    const ready = render({ parentId: 90, subtaskIndex: 1, state: 'review', subStatus: 'ready to merge' });
    expect(ready.querySelector('.line')?.textContent?.trim()).toBe('Ready to merge · lead');
  });

  it('says a sent-back ticket waits for a slot, with nothing to review', () => {
    const el = render({ state: 'review', subStatus: 'waiting for slot', reviewVerdict: 'pass' });
    expect(el.querySelector('.line')?.textContent?.trim()).toBe('Sent back, waiting for a slot');
    expect(ticketDot({ state: 'review', subStatus: 'waiting for slot' })).toBe('idle');
  });

  it('says an answered ticket waits for a slot, idle and untimed', () => {
    const el = render({ state: 'in_progress', subStatus: 'waiting for slot', progress: 'writing tests' }, 100_000, 10_000);
    expect(el.querySelector('.line')?.textContent?.trim()).toBe('Answered, waiting for a slot');
    // Idle: no running dot, as for a ticket sent back.
    expect(el.querySelector('.dot')).toBeNull();
    expect(el.querySelector('.time')).toBeNull();
    expect(ticketDot({ state: 'in_progress', subStatus: 'waiting for slot' })).toBe('idle');
  });

  it('shows conflict line', () => {
    const el = render({ parentId: 90, subtaskIndex: 2, state: 'review', subStatus: 'conflict' });
    expect(el.querySelector('.line')?.textContent?.trim()).toBe('Conflict · lead resolving');
  });
});

describe('TicketCardComponent naming', () => {
  it('shows Naming… instead of the stopgap title', () => {
    const el = render({ title: 'First line', naming: true, state: 'backlog' });
    expect(el.querySelector('.title')!.textContent).toBe('Naming…');
    expect(el.textContent).not.toContain('First line');
  });

  it('shows the title once named', () => {
    const el = render({ title: 'First line', naming: false, state: 'backlog' });
    expect(el.querySelector('.title')!.textContent).toBe('First line');
  });
});

describe('TicketCardComponent planning', () => {
  it('planning_card_is_dashed_with_claude_mark', () => {
    const el = render({ state: 'backlog', agentId: null, proposed: true }, 100_000, null, true);
    expect(el.classList).toContain('planning');
    expect(el.querySelector('hmx-claude-mark')).not.toBeNull();
    expect(el.textContent).toContain('Planning');
  });

  it('agent_draft_keeps_draft_label', () => {
    const el = render({ state: 'backlog', agentId: null, proposed: true });
    expect(el.classList).not.toContain('planning');
    expect(el.querySelector('hmx-claude-mark')).toBeNull();
    expect(el.textContent).toContain('Draft');
  });
});

describe('TicketCardComponent checks queue', () => {
  const at = (state: 'waiting' | 'running' | 'disk', holder?: string) => ({ state, holder, sinceMs: 100_000 - 65_000 });
  const read = (el: HTMLElement) => [el.querySelector('.line')?.textContent, el.querySelector('.time')?.textContent ?? null, el.querySelector('.dot')?.getAttribute('data-status')];

  it('says where the checks stand and for how long', () => {
    expect(read(render({ subStatus: 'running checks', checks: at('waiting', 'T-54'), checksQueued: true, progress: 'x' }))).toEqual(['Waiting to run checks · after T-54', '1:05', 'limited']);
    expect(read(render({ subStatus: 'running checks', checks: at('waiting'), checksQueued: true }))).toEqual(['Waiting to run checks', '1:05', 'limited']);
    expect(read(render({ subStatus: 'running checks', checks: at('running') }, 100_000, 1_000))).toEqual(['Running checks', '1:05', 'checks']);
  });

  it('an earlier failure does not hide it, and is in the tooltip', () => {
    const el = render({ subStatus: 'running checks', checks: at('running'), retries: 1, checksFailing: true });
    expect(el.querySelector('.line')?.textContent).toBe('Running checks');
    expect(el.querySelector('.line')?.getAttribute('title')).toBe('Checks failing · retry 1/3');
  });

  it('shows the checks of a merge in place of the diff and the last merge’s failure', () => {
    const el = render({ state: 'review', subStatus: 'merging', checks: at('running'), diffStat: [1, 2, 3], lastError: 'boom' });
    expect(read(el)).toEqual(['Running checks', '1:05', 'checks']);
    expect(el.querySelector('.diff')).toBeNull();
  });

  it('a blocked ticket needs you whatever its checks', () => {
    expect(render({ state: 'blocked', checks: at('running') }).querySelector('.line')?.textContent).toBe('Needs you');
  });

  it('says it waits to run checks', () => {
    const el = render({ subStatus: 'running checks', checksQueued: true, progress: 'writing tests' });
    expect(el.querySelector('.line')?.textContent).toBe('Waiting to run checks');
  });

  describe('in Review, beside the reviewer', () => {
    const card = (over: Partial<TicketDto>) => {
      TestBed.resetTestingModule();
      const el = render({ state: 'review', subStatus: 'checking and reviewing', ...over });
      return { read: read(el), who: el.querySelector('.who')?.textContent, title: el.querySelector('.line')?.getAttribute('title') ?? '' };
    };

    it('gives both states on one line', () => {
      expect(card({ checks: at('running') })).toMatchObject({ read: ['Reviewing · checks running', '1:05', 'checks'], who: 'Reviewer' });
      const waiting = card({ checks: at('waiting', 'T-54') });
      expect(waiting.read).toEqual(['Reviewing · checks waiting', '1:05', 'limited']);
      expect(waiting.title).toContain('Waiting to run checks · after T-54');
      expect(card({ checks: at('running'), reviewQueuePosition: 2 })).toMatchObject({ read: ['In review queue #2 · checks running', '1:05', 'checks'], who: 'Claude' });
    });

    it('says the review passed while the checks go on', () => {
      expect(card({ subStatus: 'running checks', checks: at('running') })).toMatchObject({ read: ['Review passed · checks running', '1:05', 'checks'], who: 'Claude' });
      expect(card({ subStatus: 'running checks', checks: at('waiting') }).read[0]).toBe('Review passed · checks waiting');
    });

    it('says the checks wait for disk space, with the waiting dot', () => {
      expect(card({ checks: at('disk') }).read).toEqual(['Reviewing · checks waiting for disk space', '1:05', 'limited']);
      expect(card({ subStatus: 'running checks', checks: at('disk') }).read[0]).toBe('Review passed · checks waiting for disk space');
      expect(card({ subStatus: 'merging', checks: at('disk') }).read).toEqual(['Checks waiting for disk space', '1:05', 'limited']);
    });

    it('keeps the round in the tooltip', () => {
      const el = card({ checks: at('running'), reviewRound: 1, reviewMaxRounds: 3 });
      expect(el.read[0]).toBe('Reviewing · checks running');
      expect(el.title).toContain('round 2/4');
    });

    it('leaves a merge and a blocked ticket as they were', () => {
      expect(card({ subStatus: 'merging', checks: at('running') }).read[0]).toBe('Running checks');
      expect(card({ state: 'blocked', checks: at('running') }).read[0]).toBe('Needs you');
    });
  });
});

describe('TicketCardComponent with Proof', () => {
  const card = (over: Partial<TicketDto>) => {
    TestBed.resetTestingModule();
    const el = render(over);
    return {
      line: el.querySelector('.line')?.textContent,
      kind: el.querySelector('.line')?.getAttribute('data-kind'),
      who: el.querySelector('.who')?.textContent,
      dot: el.querySelector('.dot')?.getAttribute('data-status') ?? null,
    };
  };

  it('waiting to prove, and proving with how far it is', () => {
    expect(card({ state: 'review', subStatus: 'proving', proof: 'queued' })).toMatchObject({ line: 'Waiting to prove', who: 'Proof', dot: null });
    expect(card({ state: 'review', subStatus: 'proving', proof: 'proving', proofProgress: [2, 5] })).toMatchObject({ line: 'Proving · 2 of 5', who: 'Proof', dot: 'running' });
    expect(card({ state: 'review', subStatus: 'proving', proof: 'proving' }).line).toBe('Proving');
  });

  it('merged says how much was proved', () => {
    expect(card({ state: 'done', proof: 'proved' })).toMatchObject({ line: 'Merged · proved', kind: 'ok' });
    expect(card({ state: 'done', proof: 'partly' })).toMatchObject({ line: 'Merged · not fully proved', kind: 'plain' });
    expect(card({ state: 'done', proof: 'nothing_to_run' }).line).toBe('Merged');
  });

  it('in Review says why Proof left it there', () => {
    expect(card({ state: 'review', proof: 'held' }).line).toBe('Waits for you to check');
    expect(card({ state: 'review', proof: 'failed' })).toMatchObject({ line: 'Proof couldn’t run', kind: 'err' });
    expect(card({ state: 'review', proof: 'gave_up' }).line).toBe('Proof gave up');
  });
});

describe('TicketCardComponent while hmux plans it', () => {
  const card = (autoPlan: TicketDto['autoPlan'], over: Partial<TicketDto> = {}, planning = false) =>
    render({ state: 'backlog', agentId: null, branch: null, proposed: true, createdByLabel: 'chat', autoPlan, ...over }, 100_000, null, planning);
  const said = (el: HTMLElement) => el.querySelector('.line')?.textContent ?? '';

  it('says where planning stands in place of Draft', () => {
    for (const [phase, words] of [['queued', 'Waiting to be planned'], ['planning', 'Planning']] as const) {
      const el = card(phase);
      expect(said(el)).toBe(`${words} · From chat`);
      expect(el.textContent).not.toMatch(/draft/i);
      expect(el.classList.contains('blocked')).toBe(false);
      TestBed.resetTestingModule();
    }
  });

  it('turns amber and shows the question while it asks', () => {
    const el = card('asking', { autoPlanQuestion: 'Which store?' }, true);
    expect(said(el)).toBe('Needs your answer');
    expect(el.querySelector('.ask')?.textContent).toBe('Which store?');
    expect(el.querySelector('.line')?.getAttribute('data-kind')).toBe('needs');
    expect(el.classList.contains('blocked')).toBe(true);
    expect(el.classList.contains('planning')).toBe(false);
  });

  it('turns amber when it could not be planned', () => {
    const el = card('failed');
    expect(said(el)).toBe('Couldn’t plan');
    expect(el.classList.contains('blocked')).toBe(true);
    expect(ticketDot({ state: 'backlog', autoPlan: 'failed' })).toBe('needs_you');
  });

  it('says Planning once while the planner works', () => {
    const el = card('planning', {}, true);
    expect(el.querySelector('.who')?.textContent).toBe('Planning');
    expect(el.querySelector('.line')).toBeNull();
  });

  it('shows a finished plan even with its planner still open', () => {
    const el = card('ready', {}, true);
    expect(said(el)).toBe('Needs your approval');
    expect(el.classList.contains('planning')).toBe(false);
  });

  it('turns amber when a plan needs approval', () => {
    const el = card('ready');
    expect(said(el)).toBe('Needs your approval');
    expect(el.querySelector('.line')?.getAttribute('data-kind')).toBe('needs');
    expect(el.classList.contains('blocked')).toBe(true);
    expect(ticketDot({ state: 'backlog', autoPlan: 'ready' })).toBe('needs_you');
  });

  it('names the ticket an unplanned one waits for, once', () => {
    expect(said(card('queued', { startsAfter: 3, waiting: true }))).toBe('Waiting for T-3 · From chat');
    TestBed.resetTestingModule();
    expect(said(card('queued', { startsAfter: 3, waiting: false }))).toBe('Waiting to be planned · From chat');
  });

  it('names everything it waits for while unplanned', () => {
    const f = TestBed.createComponent(TicketCardComponent);
    f.componentRef.setInput('ticket', { id: 3, title: 'x', state: 'backlog', autoPlan: 'queued', waiting: true, waitsFor: [wait('T-1.1'), wait('side')], retries: 0 } as TicketDto);
    f.detectChanges();
    expect(said(f.nativeElement as HTMLElement)).toBe('Waiting for T-1.1 and side');
  });

  const withInputs = (over: Partial<TicketDto>, inputs: Record<string, unknown>) => {
    const el = render(over);
    const f = TestBed.createComponent(TicketCardComponent);
    f.componentRef.setInput('ticket', { id: 3, title: 'x', state: 'in_progress', updatedMs: 0, retries: 0, ...over } as TicketDto);
    f.componentRef.setInput('now', 100_000);
    for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
    f.detectChanges();
    el.remove();
    return f.nativeElement as HTMLElement;
  };
  const who = (el: HTMLElement) => el.querySelector('.who')!.textContent!.trim();

  it('names its machine after who has it, on a linked board only', () => {
    expect(who(withInputs({ state: 'backlog' }, { machine: 'devbox' }))).toBe('Not started · devbox');
    expect(who(withInputs({ agentId: 'a' }, { machine: 'This Mac' }))).toBe('Claude · This Mac');
    expect(who(withInputs({ state: 'backlog' }, {}))).toBe('Not started');
  });

  it('says where merged work still is', () => {
    const done = (proof: TicketDto['proof']) => withInputs({ state: 'done', proof }, { unbrought: 'devbox' });
    expect(said(done(undefined))).toBe('Merged on devbox');
    expect(said(done('proved'))).toBe('Merged on devbox · proved');
    expect(said(done('partly'))).toBe('Merged on devbox · not fully proved');
    expect(done(undefined).querySelector('.dot[data-status="there"]')).not.toBeNull();
    expect(done(undefined).querySelector('.tick')).toBeNull();
    expect(said(withInputs({ state: 'done' }, {}))).toBe('Merged');
  });

  it('says a ticket is on its way', () => {
    expect(said(withInputs({ state: 'backlog', moving: { machine: 'devbox', out: true } }, {}))).toBe('Moving to devbox');
    expect(said(withInputs({ state: 'backlog', moving: { machine: 'This Mac', out: false } }, {}))).toBe('Arriving from This Mac');
  });

  it('is dimmed with no timer while its machine is away', () => {
    const el = withInputs({}, { away: true });
    expect(el.classList).toContain('away');
    expect(el.querySelector('.time')).toBeNull();
  });

});
