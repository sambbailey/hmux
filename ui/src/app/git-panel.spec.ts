import type { GitFileDto, GitStatusDto } from './api.service';
import { commitLabel, defaultSelection, groupFiles, pillAria, pillLabel, pushConfirmText, pushLabel, totals } from './git-panel';

const file = (path: string, over: Partial<GitFileDto> = {}): GitFileDto => ({
  path,
  dir: '',
  name: path,
  status: 'modified',
  added: null,
  removed: null,
  tracked: true,
  origPath: null,
  ...over,
});
const st = (over: Partial<GitStatusDto> = {}): GitStatusDto => ({
  branch: 'master',
  detached: false,
  upstream: 'origin/master',
  base: 'origin/master',
  ahead: 0,
  behind: 0,
  files: [],
  ...over,
});
const commits = (n: number) =>
  Array.from({ length: n }, (_, i) => ({ hash: `h${i}`, short: `s${i}`, subject: `subject ${i}`, author: 'a', timeSecs: 0 }));

describe('pillLabel', () => {
  it('shows branch with ahead and behind', () => {
    expect(pillLabel(st({ ahead: 18 }))).toBe('master ↑18');
    expect(pillLabel(st({ ahead: 2, behind: 1 }))).toBe('master ↑2 ↓1');
    expect(pillLabel(st({ behind: 3 }))).toBe('master ↓3');
    expect(pillLabel(st())).toBe('master');
    expect(pillLabel(st({ branch: 'HEAD detached at abc1234', detached: true }))).toBe('HEAD detached at abc1234');
  });
});

describe('pillAria', () => {
  it('summarises for screen readers', () => {
    const s = st({ ahead: 18, files: [file('a')] });
    expect(pillAria(s)).toBe('master, 18 commits ahead of origin/master, uncommitted changes');
    expect(pillAria(st({ ahead: 1 }))).toBe('master, 1 commit ahead of origin/master');
    expect(pillAria(st({ ahead: 2, behind: 1, base: 'origin/master' }))).toBe('master, 2 commits ahead of origin/master, 1 commit behind');
    expect(pillAria(st({ upstream: null, base: null }))).toBe('master, no upstream');
    expect(pillAria(st())).toBe('master, up to date with origin/master');
  });
});

describe('groupFiles / defaultSelection / totals', () => {
  const files = [file('u1', { tracked: false, status: 'untracked' }), file('t1'), file('t2'), file('u2', { tracked: false, status: 'untracked' })];
  it('splits tracked and untracked keeping order', () => {
    const g = groupFiles(files);
    expect(g.tracked.map((f) => f.path)).toEqual(['t1', 't2']);
    expect(g.untracked.map((f) => f.path)).toEqual(['u1', 'u2']);
  });
  it('checks tracked, not untracked', () => {
    expect([...defaultSelection(files)].sort()).toEqual(['t1', 't2']);
  });
  it('totals ignore null counts', () => {
    expect(totals([file('a', { added: 3, removed: 1 }), file('b'), file('c', { added: 2, removed: 0 })])).toEqual({ added: 5, removed: 1 });
  });
});

describe('labels', () => {
  it('commitLabel pluralises', () => {
    expect(commitLabel(3)).toBe('Commit 3 files');
    expect(commitLabel(1)).toBe('Commit 1 file');
    expect(commitLabel(0)).toBe('Commit 0 files');
  });
  it('pushLabel', () => {
    expect(pushLabel(st({ ahead: 18 }))).toEqual({ text: 'Push ↑18', enabled: true });
    expect(pushLabel(st({ upstream: null, base: null }))).toEqual({ text: 'Publish branch', enabled: true });
    expect(pushLabel(st())).toEqual({ text: 'Push', enabled: false });
    expect(pushLabel(st({ branch: 'HEAD detached at abc', detached: true, upstream: null }))).toEqual({ text: 'Push', enabled: false });
  });
  it('pushConfirmText', () => {
    expect(pushConfirmText(st({ ahead: 18 }), commits(5))).toBe('Push 18 commits from master to origin/master?');
    expect(pushConfirmText(st({ ahead: 1 }), commits(1))).toBe('Push 1 commit from master to origin/master?');
    expect(pushConfirmText(st({ branch: 'feat', upstream: null, base: 'master', ahead: 3 }), commits(3))).toBe(
      'Publish feat to origin/feat with 3 commits?',
    );
  });
});
