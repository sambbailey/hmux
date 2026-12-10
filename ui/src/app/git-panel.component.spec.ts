import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitFileDiffDto, type GitFileDto, type GitLogDto, type GitStatusDto, type LastCommitDto } from './api.service';
import { GitPanelComponent } from './git-panel.component';

const file = (path: string, over: Partial<GitFileDto> = {}): GitFileDto => {
  const i = path.lastIndexOf('/');
  return {
    path,
    dir: i < 0 ? '' : path.slice(0, i),
    name: path.slice(i + 1),
    status: 'modified',
    added: 2,
    removed: 1,
    tracked: true,
    origPath: null,
    ...over,
  };
};
const untracked = (path: string) => file(path, { status: 'untracked', tracked: false, added: null, removed: null });
const status = (over: Partial<GitStatusDto> = {}): GitStatusDto => ({
  branch: 'master',
  detached: false,
  upstream: 'origin/master',
  base: 'origin/master',
  ahead: 18,
  behind: 0,
  files: [file('src/a.ts'), file('b.ts'), untracked('notes/new.md')],
  ...over,
});
const commits = (n: number): GitLogDto => ({
  total: n,
  commits: Array.from({ length: n }, (_, i) => ({ hash: `h${i}`, short: `s${i}`, subject: `subject ${i}`, author: 'Sam', timeSecs: 1 })),
});
let lastCommit: LastCommitDto | null = null;
const last = (over: Partial<LastCommitDto> = {}): LastCommitDto => ({
  hash: 'abc123full',
  short: 'abc123',
  subject: 'feat: last one',
  message: 'feat: last one',
  timeSecs: Math.floor(Date.now() / 1000) - 120,
  pushed: false,
  merge: false,
  undoable: true,
  ...over,
});
const diffOf = (over: Partial<GitFileDiffDto> = {}): GitFileDiffDto => ({ oldText: 'one\ntwo\n', newText: 'one\nTWO\n', binary: false, tooLarge: false, ...over });

function setup(st: GitStatusDto | null = status(), log: GitLogDto = commits(18)) {
  const api = {
    gitStatus: vi.fn(async (_w: string) => structuredClone(st)),
    gitLog: vi.fn(async (_w: string, _n: number) => structuredClone(log)),
    gitFileDiff: vi.fn(async (_w: string, _p: string) => diffOf()),
    gitCommit: vi.fn(async (_w: string, _p: string[], _m: string) => undefined as void),
    gitPush: vi.fn(async (_w: string) => ({ pushed: 18, upstream: 'origin/master' })),
    gitLastCommit: vi.fn(async (_w: string): Promise<LastCommitDto | null> => structuredClone(lastCommit)),
    gitUndoCommit: vi.fn(async (_w: string, _h: string) => ({ message: 'feat: last one', paths: ['src/a.ts'] })),
    gitRedoCommit: vi.fn(async (_w: string, _h: string) => undefined as void),
    gitAmend: vi.fn(async (_w: string, _p: string[], _m: string) => undefined as void),
    gitFetch: vi.fn(async (_w: string) => undefined as void),
    gitPull: vi.fn(async (_w: string) => 2),
    gitSwitchBranch: vi.fn(async (_w: string, _n: string, _c: boolean) => undefined as void),
    gitSuggestMessage: vi.fn(async (_w: string, _p: string[], _c: string | null) => 'feat: drafted by claude'),
    gitGraph: vi.fn(async (_w: string, _n: number) => ({
      defaultBranch: 'master',
      commits: [],
      more: false,
      tags: [],
      branches: [
        { name: 'master', hash: 'a', remote: false, current: true, upstream: 'origin/master', ahead: 0, behind: 0, timeSecs: 3 },
        { name: 'feature/x', hash: 'b', remote: false, current: false, upstream: null, ahead: 1, behind: 0, timeSecs: 2 },
        { name: 'hmux/t-7-thing', hash: 'c', remote: false, current: false, upstream: null, ahead: 1, behind: 0, timeSecs: 1 },
      ],
    })),
    boardState: vi.fn(async (_w: string) => ({ tickets: [{ id: 7, title: 'Thing', branch: 'hmux/t-7-thing', state: 'review' }] })),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const fixture = TestBed.createComponent(GitPanelComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      fixture.detectChanges();
    }
  };
  const q = <T extends Element = HTMLElement>(sel: string) => el.querySelector<T>(sel);
  const qa = <T extends Element = HTMLElement>(sel: string) => Array.from(el.querySelectorAll<T>(sel));
  const click = async (sel: string | HTMLElement) => {
    (typeof sel === 'string' ? q(sel)! : sel).click();
    await settle();
  };
  const buttonByText = (t: string) => qa<HTMLButtonElement>('button').find((b) => b.textContent!.trim().startsWith(t))!;
  const type = async (v: string) => {
    const ta = q<HTMLTextAreaElement>('.msg')!;
    ta.value = v;
    ta.dispatchEvent(new Event('input'));
    await settle();
  };
  return { api, fixture, el, settle, q, qa, click, buttonByText, type };
}

describe('GitPanelComponent', () => {
  beforeEach(() => {
    lastCommit = null;
  });
  it('Changes tab groups Tracked and Untracked with counts', async () => {
    const { settle, q, qa, el } = setup();
    await settle();
    expect(q('.tab.on')?.textContent).toContain('Changes (3)');
    const names = qa('.group-name').map((n) => n.textContent);
    expect(names).toEqual(['Tracked', 'Untracked']);
    const rows = qa('.file');
    expect(rows).toHaveLength(3);
    expect(rows[0].textContent).toContain('a.ts');
    expect(rows[0].textContent).toContain('+2');
    expect(rows[0].textContent).toContain('−1');
    expect(rows[2].textContent).toContain('new.md');
    expect(rows[2].querySelector('.counts-col')).toBeNull();
    expect(el.textContent).toContain('master');
    expect(el.textContent).toContain('↑18');
    expect(el.textContent).toContain('origin/master');
  });

  it('History tab lists unpushed commits and "Up to date with origin/master" when none', async () => {
    const a = setup(status(), commits(3));
    await a.settle();
    await a.click(a.buttonByText('History'));
    expect(a.qa('.commit-row')).toHaveLength(3);
    expect(a.q('.commit-row')?.textContent).toContain('subject 0');
    expect(a.q('.commit-row')?.textContent).toContain('Sam');
    TestBed.resetTestingModule();
    const b = setup(status({ ahead: 0 }), commits(0));
    await b.settle();
    await b.click(b.buttonByText('History'));
    expect(b.q('.history')?.textContent).toContain('Up to date with origin/master');
  });

  it('History notes commits past the cap', async () => {
    const log = commits(3);
    log.total = 250;
    const { settle, click, buttonByText, q } = setup(status(), log);
    await settle();
    await click(buttonByText('History'));
    expect(q('.more')?.textContent).toContain('and 247 more');
  });

  it('shows a message for a non-repo', async () => {
    const { settle, el } = setup(null);
    await settle();
    expect(el.textContent).toContain('not a git repository');
  });

  it('is keyboard reachable: native buttons, checkboxes and labels', async () => {
    const { settle, qa } = setup();
    await settle();
    expect(qa('.file-btn').every((b) => b.tagName === 'BUTTON')).toBe(true);
    expect(qa<HTMLInputElement>('.file-box').every((b) => b.type === 'checkbox' && !!b.getAttribute('aria-label'))).toBe(true);
    expect(qa('[role="tab"]')).toHaveLength(2);
  });

  describe('Zed-like actions', () => {
    it('branch menu lists branches and tickets, switches and creates', async () => {
      const { settle, api, click, qa, q, fixture, el } = setup();
      await settle();
      await click('.bsw');
      const items = qa('.bmenu .mi').map((b) => b.textContent!.replace(/\s+/g, ' ').trim());
      expect(items[0]).toContain('master');
      expect(items.some((t) => t.includes('feature/x'))).toBe(true);
      expect(items.some((t) => t.includes('T-7') && t.includes('Thing'))).toBe(true);
      expect(items.some((t) => t.startsWith('hmux/t-7'))).toBe(false);
      await click(qa<HTMLButtonElement>('.bmenu .mi').find((b) => b.textContent!.includes('feature/x'))!);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feature/x', false);
      await click('.bsw');
      const input = q<HTMLInputElement>('.bsearch')!;
      input.value = 'new-thing';
      input.dispatchEvent(new Event('input'));
      fixture.detectChanges();
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
      await settle();
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'new-thing', true);
      void el;
    });

    it('picking a ticket in the branch menu emits openTicket', async () => {
      const { settle, click, qa, fixture } = setup();
      const got: number[] = [];
      fixture.componentInstance.openTicket.subscribe((n) => got.push(n));
      await settle();
      await click('.bsw');
      await click(qa<HTMLButtonElement>('.bmenu .mi').find((b) => b.textContent!.includes('T-7'))!);
      expect(got).toEqual([7]);
    });

  });
});
