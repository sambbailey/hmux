import { TestBed } from '@angular/core/testing';
import { TicketDto } from '../api.service';
import { TicketCardComponent } from './ticket-card.component';

function render(over: Partial<TicketDto>, now = 100_000, agentSinceMs: number | null = null) {
  const t: TicketDto = {
    id: 3, title: 'Fix it', description: '', acceptance: '', state: 'in_progress', subStatus: null, position: 0,
    blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
    createdMs: 0, updatedMs: 40_000, agentId: 'a1', branch: 'b', diffStat: null, checksFailing: false, retries: 0, ...over,
  };
  const f = TestBed.createComponent(TicketCardComponent);
  f.componentRef.setInput('ticket', t);
  f.componentRef.setInput('now', now);
  f.componentRef.setInput('maxRetries', 3);
  f.componentRef.setInput('agentSinceMs', agentSinceMs);
  f.detectChanges();
  return f.nativeElement as HTMLElement;
}

describe('TicketCardComponent', () => {
  it('shows id, title, progress, elapsed and diff stat', () => {
    const el = render({ progress: 'writing tests', diffStat: [2, 10, 3] });
    expect(el.textContent).toContain('T-3');
    expect(el.textContent).toContain('Fix it');
    expect(el.textContent).toContain('writing tests');
    expect(el.textContent).toContain('1:00');
    expect(el.textContent).toContain('2 files');
    expect(el.textContent).toContain('+10');
    expect(el.textContent).toContain('−3');
  });

  it('times from the agent status change, like its tab, not the last ticket update', () => {
    // Agent has been running 7:20; the ticket was touched (progress, diff) 1:56 ago.
    const el = render({ updatedMs: 200_000 - 116_000 }, 200_000, 200_000 - 440_000);
    expect(el.querySelector('.time')?.textContent).toBe('7:20');
  });

  it('shows badges', () => {
    const el = render({
      behindBase: true, baseConflicts: ['a.ts'], baseBranch: 'master',
      checksFailing: true, retries: 2, proposed: true, createdByLabel: 'T-1',
    });
    const tags = [...el.querySelectorAll('.hmx-tag')].map((n) => n.textContent?.trim());
    expect(tags).toEqual(['conflicts with master', 'checks failing', 'retries 2/3', 'proposed', 'from T-1']);
  });

  it('shows an "after T-N" tag while waiting and none otherwise', () => {
    const tags = (over: object) => [...render(over).querySelectorAll('.hmx-tag')].map((n) => n.textContent?.trim());
    expect(tags({ state: 'backlog', startsAfter: 3, waiting: true })).toEqual(['after T-3']);
    expect(tags({ state: 'backlog', startsAfter: 3, waiting: false })).toEqual([]);
    expect(tags({ state: 'backlog' })).toEqual([]);
  });

  it('shows no badge for a clean behind-base ticket, only for conflicts', () => {
    const clean = render({ behindBase: true, baseConflicts: [] });
    expect(clean.querySelector('.badges')).toBeNull();
    const conflicted = render({ behindBase: true, baseConflicts: ['a.ts', 'b.ts'], baseBranch: 'master' });
    const tag = conflicted.querySelector('.hmx-tag') as HTMLElement;
    expect(tag.textContent?.trim()).toBe('conflicts with master');
    expect(tag.title).toBe('a.ts\nb.ts');
  });

  it('shows the merge error on a review card', () => {
    const el = render({ state: 'review', lastError: 'commit or stash in /r first' });
    expect(el.querySelector('.err')?.textContent).toContain('commit or stash in /r first');
    expect(render({ state: 'review' }).querySelector('.err')).toBeNull();
  });

  it('review ticket gets a done-coloured dot, backlog an idle one', () => {
    expect(render({ state: 'review' }).querySelector('.dot')!.getAttribute('data-status')).toBe('done');
    expect(render({ state: 'backlog' }).querySelector('.dot')!.getAttribute('data-status')).toBe('idle');
  });

  it('shows "Completed in" on a done ticket with working time', () => {
    const el = render({ state: 'done', activeMs: 72 * 60_000 });
    expect(el.querySelector('.completed')?.textContent).toContain('Completed in 1h 12m');
  });

  it('hides "Completed in" when not done or no time recorded', () => {
    expect(render({ state: 'review', activeMs: 60_000 }).textContent).not.toContain('Completed in');
    expect(render({ state: 'done', activeMs: null }).textContent).not.toContain('Completed in');
    expect(render({ state: 'done' }).textContent).not.toContain('Completed in');
  });
});
