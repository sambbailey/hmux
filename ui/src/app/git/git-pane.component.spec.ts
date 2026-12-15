import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitCommitDto, type GitFileDto, type GitStatusDto } from '../api.service';
import { GitPaneComponent, commitAge, initials } from './git-pane.component';
import { flatGroup } from './git-files.component';
import { GitViewService } from './git-view.service';

const file = (path: string, over: Partial<GitFileDto> = {}): GitFileDto => {
  const i = path.lastIndexOf('/');
  return { path, dir: i < 0 ? '' : path.slice(0, i), name: path.slice(i + 1), status: 'modified', added: 3, removed: 1, tracked: true, origPath: null, ...over };
};
const status = (over: Partial<GitStatusDto> = {}): GitStatusDto => ({
  branch: 'master',
  detached: false,
  upstream: 'origin/master',
  base: 'origin/master',
  ahead: 2,
  behind: 0,
  files: [file('ui/src/app/b.ts'), file('a.ts'), file('docs/new.md', { status: 'untracked', tracked: false, added: null, removed: null })],
  ...over,
});
const now = Math.floor(Date.now() / 1000);
const commit = (i: number): GitCommitDto => ({ hash: `h${i}`.padEnd(40, '0'), short: `h${i}`, subject: `subject ${i}`, author: 'Sam Bailey', timeSecs: now - 7200 });

function setup(st: GitStatusDto | null = status(), commits = [commit(0), commit(1), commit(2)], total = 3) {
  const api = {
    gitStatus: vi.fn(async (_w: string) => structuredClone(st)),
    gitBranchLog: vi.fn(async (_w: string, _n: number) => ({ commits: structuredClone(commits), total })),
    gitLastCommit: vi.fn(async () => null),
    gitPush: vi.fn(async (_w: string) => ({ pushed: 2, upstream: 'origin/master' })),
    gitFetch: vi.fn(async (_w: string) => undefined as void),
    gitGraph: vi.fn(async () => ({ defaultBranch: 'master', more: false, commits: [], tags: [], branches: [] })),
    boardState: vi.fn(async () => ({ tickets: [] })),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(GitPaneComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 4; i++) {
      await new Promise((r) => setTimeout(r, 0));
      f.detectChanges();
    }
  };
  const tabs = () => Array.from(el.querySelectorAll<HTMLButtonElement>('[role="tab"]'));
  const btn = (t: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim().startsWith(t))!;
  return { f, el, api, settle, tabs, btn, svc: TestBed.inject(GitViewService) };
}

describe('GitPaneComponent', () => {
  it('shows the branch, ahead count and Changes count', async () => {
    const { el, settle, tabs } = await setup();
    await settle();
    expect(el.querySelector('.bn')!.textContent).toBe('master');
    expect(el.querySelector('.ab')!.textContent).toBe('↑2');
    expect(tabs()[0].getAttribute('aria-selected')).toBe('true');
    expect(tabs()[0].querySelector('.n')!.textContent).toBe('3');
  });

  it('changes_tab_lists_tracked_and_untracked_by_path_with_folders', async () => {
    const { el, settle } = await setup();
    await settle();
    const lists = Array.from(el.querySelectorAll('hmx-git-files'));
    expect(lists.map((l) => l.querySelector('.sum > span:not(.mono)')!.textContent)).toEqual(['Tracked', 'Untracked']);
    expect(Array.from(lists[0].querySelectorAll('.nm')).map((n) => n.textContent)).toEqual(['a.ts', 'b.ts']);
    expect(lists[0].querySelectorAll('.fd')[0].textContent).toBe('ui/src/app');
    expect(lists[0].querySelector('.dir')).toBeNull();
  });

  it('history_tab_lists_commits_with_unpushed_marks', async () => {
    const { el, settle, tabs } = await setup();
    await settle();
    tabs()[1].click();
    await settle();
    const rows = Array.from(el.querySelectorAll('.commit'));
    expect(rows.map((r) => r.querySelector('.st')!.textContent)).toEqual(['subject 0', 'subject 1', 'subject 2']);
    expect(rows.map((r) => !!r.querySelector('.up'))).toEqual([true, true, false]);
    expect(rows[0].querySelector('.av')!.textContent).toBe('SB');
    expect(rows[0].querySelector('.meta')!.textContent).toContain('2h ago');
  });

  it('no upstream: nothing is marked unpushed and Push publishes', async () => {
    const { el, settle, tabs, btn } = await setup(status({ upstream: null }));
    await settle();
    expect(btn('Publish branch')).toBeTruthy();
    tabs()[1].click();
    await settle();
    expect(el.querySelector('.up')).toBeNull();
  });

  it('push pushes and says so', async () => {
    const { api, settle, btn, svc } = await setup();
    await settle();
    btn('Push ↑2').click();
    await settle();
    expect(api.gitPush).toHaveBeenCalledWith('w1');
    expect(svc.note()?.text).toBe('Pushed 2 commits to origin/master.');
  });

  it('nothing to push: no Push button', async () => {
    const { settle, btn } = await setup(status({ ahead: 0 }));
    await settle();
    expect(btn('Push')).toBeUndefined();
  });

  it('the branch button opens the branch picker', async () => {
    const { el, settle } = await setup();
    await settle();
    expect(el.querySelector('hmx-git-branch-picker')).toBeNull();
    el.querySelector<HTMLButtonElement>('.brbtn')!.click();
    await settle();
    expect(el.querySelector('hmx-git-branch-picker')).toBeTruthy();
    expect(el.querySelector('.brbtn')!.getAttribute('aria-expanded')).toBe('true');
  });

  it('fetch fetches', async () => {
    const { api, settle, btn } = await setup();
    await settle();
    btn('Fetch').click();
    await settle();
    expect(api.gitFetch).toHaveBeenCalledWith('w1');
  });

  it('a commit click asks to show that commit, and the open one is highlighted', async () => {
    const { f, el, settle, tabs } = await setup();
    const opened: string[] = [];
    f.componentInstance.openCommit.subscribe((c) => opened.push(c.hash));
    await settle();
    tabs()[1].click();
    await settle();
    el.querySelectorAll<HTMLButtonElement>('.commit')[1].click();
    expect(opened).toEqual([commit(1).hash]);
    f.componentRef.setInput('openHash', commit(1).hash);
    await settle();
    expect(Array.from(el.querySelectorAll('.commit')).map((c) => c.classList.contains('sel'))).toEqual([false, true, false]);
  });

  it('more history than shown offers the Git view', async () => {
    const { el, settle, tabs } = await setup(status(), [commit(0)], 1204);
    await settle();
    tabs()[1].click();
    await settle();
    expect(el.querySelector('.more')!.textContent).toContain('1 of 1204');
  });
});

describe('GitPaneComponent opening', () => {
  it('opens_with_the_known_status_and_history_before_any_load_returns', () => {
    const never = () => new Promise<never>(() => {});
    const api = { gitStatus: vi.fn(never), gitBranchLog: vi.fn(never), gitLastCommit: vi.fn(never), boardState: vi.fn(never) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(GitViewService);
    svc.putStatus('w1', status());
    svc.putLog('w1', { commits: [commit(0)], total: 1 });
    const f = TestBed.createComponent(GitPaneComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.bn')!.textContent).toBe('master');
    expect(el.querySelectorAll('hmx-git-files').length).toBe(2);
    expect(el.querySelector('.msg')).toBeTruthy();
    f.componentInstance.tab.set('history');
    f.detectChanges();
    expect(el.querySelectorAll('.commit').length).toBe(1);
  });

  it('a clean repo opens straight to Nothing to commit, with the last commit line', () => {
    const never = () => new Promise<never>(() => {});
    const api = { gitStatus: vi.fn(never), gitBranchLog: vi.fn(never), gitLastCommit: vi.fn(never), boardState: vi.fn(never) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(GitViewService);
    svc.putStatus('w1', status({ files: [] }));
    svc.putLast('w1', { hash: 'abc', short: 'abc', subject: 'feat: last', message: 'feat: last', timeSecs: now - 60, pushed: true, merge: false, undoable: false });
    const f = TestBed.createComponent(GitPaneComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.msg')).toBeNull();
    expect(el.querySelector('.note.clean')!.textContent).toContain('Nothing to commit');
    expect(el.querySelector('.last')!.textContent).toContain('feat: last');
  });
});

describe('git pane helpers', () => {
  it('initials', () => {
    expect(initials('Sam Bailey')).toBe('SB');
    expect(initials('duncan')).toBe('D');
    expect(initials('  Rachel  Ann Williams ')).toBe('RA');
  });

  it('commitAge', () => {
    const t = 1_000_000;
    expect(commitAge(t, t * 1000 + 5_000)).toBe('just now');
    expect(commitAge(t, t * 1000 + 2 * 3_600_000)).toBe('2h ago');
  });

  it('flatGroup sorts by path and names each folder', () => {
    const g = flatGroup([
      { path: 'z/y.ts', status: 'M', added: 1, removed: 0 },
      { path: 'a.ts', status: 'A', added: 1, removed: 0 },
    ]);
    expect(g).toHaveLength(1);
    expect(g[0].files.map((f) => [f.name, f.fdir])).toEqual([
      ['a.ts', ''],
      ['y.ts', 'z'],
    ]);
    expect(flatGroup([])).toEqual([]);
  });
});
