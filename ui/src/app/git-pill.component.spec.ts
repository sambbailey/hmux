import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitStatusDto } from './api.service';
import { GitPillComponent } from './git-pill.component';

const status = (over: Partial<GitStatusDto> = {}): GitStatusDto => ({
  branch: 'master',
  detached: false,
  upstream: 'origin/master',
  base: 'origin/master',
  ahead: 18,
  behind: 0,
  files: [],
  ...over,
});

function setup(initial: GitStatusDto | null) {
  const gitStatus = vi.fn(async (_id: string): Promise<GitStatusDto | null> => initial);
  const gitLog = vi.fn(async (_id: string, _n: number) => ({
    total: 7,
    commits: [{ hash: 'h1', short: 's1', subject: 'first subject', author: 'a', timeSecs: 1 }],
  }));
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { gitStatus, gitLog } }] });
  const fixture = TestBed.createComponent(GitPillComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.detectChanges();
  return { fixture, gitStatus, gitLog, el: fixture.nativeElement as HTMLElement };
}
const settle = async (f: { detectChanges(): void }) => {
  await new Promise((r) => setTimeout(r, 0));
  f.detectChanges();
};

describe('GitPillComponent', () => {
  it('shows branch and ahead count', async () => {
    const { fixture, el } = setup(status());
    await settle(fixture);
    expect(el.querySelector('.pill')?.textContent).toContain('master ↑18');
    expect(el.querySelector('.pill')?.getAttribute('aria-label')).toBe('master, 18 commits ahead of origin/master');
    expect(el.querySelector('.dot')).toBeNull();
  });

  it('hidden for a non-repo', async () => {
    const { fixture, el } = setup(null);
    const repo: boolean[] = [];
    fixture.componentInstance.repo.subscribe((r) => repo.push(r));
    await settle(fixture);
    expect(el.querySelector('.pill')).toBeNull();
    expect(el.classList.contains('hidden')).toBe(true);
    expect(repo.at(-1)).not.toBe(true);
  });

  it('shows a dot when dirty', async () => {
    const f = { path: 'a', dir: '', name: 'a', status: 'modified' as const, added: 1, removed: 0, tracked: true, origPath: null };
    const { fixture, el } = setup(status({ files: [f] }));
    await settle(fixture);
    expect(el.querySelector('.dot')).not.toBeNull();
    expect(el.querySelector('.pill')?.getAttribute('aria-label')).toContain('uncommitted changes');
  });

  it('refreshes on window focus and when refresh changes', async () => {
    const { fixture, gitStatus } = setup(status());
    await settle(fixture);
    expect(gitStatus).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new Event('focus'));
    await settle(fixture);
    expect(gitStatus).toHaveBeenCalledTimes(2);
    fixture.componentRef.setInput('refresh', 1);
    fixture.detectChanges();
    await settle(fixture);
    expect(gitStatus).toHaveBeenCalledTimes(3);
  });

  it('a refresh keeps the repo flag and status (a git action must not close the Git view)', async () => {
    const { fixture, el } = setup(status());
    const repo: boolean[] = [];
    fixture.componentInstance.repo.subscribe((r) => repo.push(r));
    await settle(fixture);
    repo.length = 0;
    fixture.componentRef.setInput('refresh', 1);
    fixture.detectChanges();
    expect(repo).not.toContain(false);
    expect(el.querySelector('.pill')).not.toBeNull();
    await settle(fixture);
    expect(repo).not.toContain(false);
  });

  it('switching workspace resets the repo flag until the new status loads', async () => {
    const { fixture } = setup(status());
    const repo: boolean[] = [];
    fixture.componentInstance.repo.subscribe((r) => repo.push(r));
    await settle(fixture);
    fixture.componentRef.setInput('workspaceId', 'w2');
    fixture.detectChanges();
    expect(repo.at(-1)).toBe(false);
  });

  it('click opens a summary card with recent commits; Esc closes', async () => {
    const { fixture, el, gitLog } = setup(status());
    await settle(fixture);
    el.querySelector<HTMLButtonElement>('.pill')!.click();
    await settle(fixture);
    const card = el.querySelector('.card')!;
    expect(gitLog).toHaveBeenCalledWith('w1', 5);
    expect(card.textContent).toContain('↑18 ahead');
    expect(card.textContent).toContain('first subject');
    expect(card.textContent).toContain('and 6 more');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await settle(fixture);
    expect(el.querySelector('.card')).toBeNull();
  });

  it('prefetches commits so the card shows them on the first frame of hover', async () => {
    const { fixture, el, gitLog } = setup(status());
    await settle(fixture);
    expect(gitLog).toHaveBeenCalledWith('w1', 5);
    el.dispatchEvent(new Event('pointerenter'));
    fixture.detectChanges();
    expect(el.querySelector('.card .commits')?.textContent).toContain('first subject');
  });

  it('card header truncates long branch/upstream and exposes full text via title', async () => {
    const long = 'fix/YGP-328-resend-rates-with-a-very-long-suffix';
    const { fixture, el } = setup(status({ branch: long, upstream: 'origin/' + long }));
    await settle(fixture);
    el.querySelector<HTMLElement>('.pill')!.click();
    await settle(fixture);
    expect(el.querySelector('.row-head .title')?.getAttribute('title')).toBe(long);
    expect(el.querySelector('.row-head .upstream')?.getAttribute('title')).toBe('origin/' + long);
  });

  it('card buttons emit open view / push', async () => {
    const { fixture, el } = setup(status());
    const got: string[] = [];
    fixture.componentInstance.open.subscribe((w) => got.push(w));
    await settle(fixture);
    const openCard = async () => {
      el.querySelector<HTMLButtonElement>('.pill')!.click();
      await settle(fixture);
    };
    await openCard();
    expect([...el.querySelectorAll<HTMLButtonElement>('.act')].map((b) => b.textContent!.trim())).not.toContain('History');
    [...el.querySelectorAll<HTMLButtonElement>('.act')].find((b) => b.textContent!.trim() === 'Open')!.click();
    await openCard();
    [...el.querySelectorAll<HTMLButtonElement>('.act')].find((b) => b.textContent!.includes('Push ↑18'))!.click();
    expect(got).toEqual(['view', 'push']);
  });

  it('hover opens the card and leaving closes it after a grace; click pins it', async () => {
    const { fixture, el } = setup(status());
    await settle(fixture);
    el.dispatchEvent(new Event('pointerenter'));
    await settle(fixture);
    expect(el.querySelector('.card')).not.toBeNull();
    el.dispatchEvent(new Event('pointerleave'));
    await new Promise((r) => setTimeout(r, 250));
    fixture.detectChanges();
    expect(el.querySelector('.card')).toBeNull();
    // Click while hovering pins it: it survives the pointer leaving.
    el.dispatchEvent(new Event('pointerenter'));
    await settle(fixture);
    el.querySelector<HTMLButtonElement>('.pill')!.click();
    await settle(fixture);
    el.dispatchEvent(new Event('pointerleave'));
    await new Promise((r) => setTimeout(r, 250));
    fixture.detectChanges();
    expect(el.querySelector('.card')).not.toBeNull();
  });

  it('polls every 30 s', async () => {
    vi.useFakeTimers();
    try {
      const { fixture, gitStatus } = setup(status());
      await vi.advanceTimersByTimeAsync(1);
      expect(gitStatus).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(30_000);
      expect(gitStatus).toHaveBeenCalledTimes(2);
      fixture.destroy();
    } finally {
      vi.useRealTimers();
    }
  });
});
