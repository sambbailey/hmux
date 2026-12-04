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
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { gitStatus } }] });
  const fixture = TestBed.createComponent(GitPillComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.detectChanges();
  return { fixture, gitStatus, el: fixture.nativeElement as HTMLElement };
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
