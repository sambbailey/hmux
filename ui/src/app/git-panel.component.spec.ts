import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitFileDiffDto, type GitFileDto, type GitLogDto, type GitStatusDto } from './api.service';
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
const diffOf = (over: Partial<GitFileDiffDto> = {}): GitFileDiffDto => ({ oldText: 'one\ntwo\n', newText: 'one\nTWO\n', binary: false, tooLarge: false, ...over });

function setup(st: GitStatusDto | null = status(), log: GitLogDto = commits(18)) {
  const api = {
    gitStatus: vi.fn(async (_w: string) => structuredClone(st)),
    gitLog: vi.fn(async (_w: string, _n: number) => structuredClone(log)),
    gitFileDiff: vi.fn(async (_w: string, _p: string) => diffOf()),
    gitCommit: vi.fn(async (_w: string, _p: string[], _m: string) => undefined as void),
    gitPush: vi.fn(async (_w: string) => ({ pushed: 18, upstream: 'origin/master' })),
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

  it('clicking a row shows its diff', async () => {
    const { api, settle, qa, q, click } = setup();
    await settle();
    await click(qa('.file-btn')[0]);
    expect(api.gitFileDiff).toHaveBeenCalledWith('w1', 'src/a.ts');
    const rows = qa('.diff .row');
    expect(rows.some((r) => r.classList.contains('add') && r.textContent!.includes('TWO'))).toBe(true);
    expect(rows.some((r) => r.classList.contains('del') && r.textContent!.includes('two'))).toBe(true);
    expect(q('.diff-head')?.textContent).toContain('src/a.ts');
  });

  it('shows notes for binary and too large files', async () => {
    const { api, settle, qa, q, click } = setup();
    await settle();
    api.gitFileDiff.mockResolvedValueOnce(diffOf({ binary: true, oldText: null, newText: null }));
    await click(qa('.file-btn')[0]);
    expect(q('.diff-pane')?.textContent).toContain('Binary file');
    api.gitFileDiff.mockResolvedValueOnce(diffOf({ tooLarge: true, oldText: null, newText: null }));
    await click(qa('.file-btn')[1]);
    expect(q('.diff-pane')?.textContent).toContain('Too large');
  });

  it('tracked start checked, untracked unchecked, group checkbox toggles all', async () => {
    const { settle, qa, q, click } = setup();
    await settle();
    const boxes = () => qa<HTMLInputElement>('.file-box').map((b) => b.checked);
    expect(boxes()).toEqual([true, true, false]);
    expect(q('.commit .btn')?.textContent).toContain('Commit 2 files');
    await click(q('[data-group="tracked"]')!); // all checked -> uncheck all
    expect(boxes()).toEqual([false, false, false]);
    await click(q('[data-group="untracked"]')!);
    expect(boxes()).toEqual([false, false, true]);
    await click(q('[data-group="tracked"]')!);
    expect(boxes()).toEqual([true, true, true]);
    expect(q('.commit .btn')?.textContent).toContain('Commit 3 files');
  });

  it('commit button disabled until message and selection', async () => {
    const { settle, q, qa, click, type } = setup();
    await settle();
    const btn = () => q<HTMLButtonElement>('.commit .btn')!;
    expect(btn().disabled).toBe(true);
    await type('hello');
    expect(btn().disabled).toBe(false);
    await click(q('[data-group="tracked"]')!);
    expect(qa<HTMLInputElement>('.file-box').every((b) => !b.checked)).toBe(true);
    expect(btn().disabled).toBe(true);
  });

  it('commit calls gitCommit with the checked paths and clears the message', async () => {
    const { api, settle, q, click, type, fixture } = setup();
    await settle();
    const changed = vi.fn();
    fixture.componentInstance.changed.subscribe(changed);
    await type('  fix things  ');
    api.gitStatus.mockClear();
    await click('.commit .btn');
    await settle();
    expect(api.gitCommit).toHaveBeenCalledWith('w1', ['src/a.ts', 'b.ts'], '  fix things  ');
    expect(api.gitStatus.mock.calls.length).toBeGreaterThanOrEqual(2); // fresh list before, refresh after
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('');
    expect(changed).toHaveBeenCalledTimes(1);
    expect(q('.notice')?.textContent).toContain('Committed 2 files');
  });

  it('commit error is shown and the message is kept', async () => {
    const { api, settle, q, click, type } = setup();
    await settle();
    api.gitCommit.mockRejectedValueOnce('pre-commit hook failed: lint says no');
    await type('msg');
    await click('.commit .btn');
    expect(q('.error')?.textContent).toContain('lint says no');
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('msg');
  });

  it('commit drops a checked file that vanished instead of failing the rest', async () => {
    const { api, settle, click, type } = setup();
    await settle();
    await type('msg');
    api.gitStatus.mockResolvedValue(status({ files: [file('b.ts')] }));
    await click('.commit .btn');
    expect(api.gitCommit).toHaveBeenCalledWith('w1', ['b.ts'], 'msg');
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

  it('push asks first with the commit count, then calls gitPush', async () => {
    const { api, settle, q, click, buttonByText } = setup();
    await settle();
    expect(buttonByText('Push ↑18')).toBeTruthy();
    await click(buttonByText('Push ↑18'));
    expect(api.gitPush).not.toHaveBeenCalled();
    expect(q('.confirm')?.textContent).toContain('Push 18 commits from master to origin/master?');
    expect(q('.confirm')?.textContent).toContain('subject 0');
    await click(q<HTMLButtonElement>('.confirm .btn.primary')!);
    expect(api.gitPush).toHaveBeenCalledWith('w1');
    expect(q('.confirm')).toBeNull();
    expect(q('.notice')?.textContent).toContain('Pushed 18 commits to origin/master');
  });

  it('cancel does not push', async () => {
    const { api, settle, q, click, buttonByText } = setup();
    await settle();
    await click(buttonByText('Push ↑18'));
    await click(buttonByText('Cancel'));
    expect(q('.confirm')).toBeNull();
    expect(api.gitPush).not.toHaveBeenCalled();
  });

  it("push error shows git's message", async () => {
    const { api, settle, q, click, buttonByText } = setup();
    await settle();
    api.gitPush.mockRejectedValueOnce('! [rejected] master -> master (non-fast-forward)');
    await click(buttonByText('Push ↑18'));
    await click(q<HTMLButtonElement>('.confirm .btn.primary')!);
    expect(q('.error')?.textContent).toContain('non-fast-forward');
    expect(api.gitPush).toHaveBeenCalledTimes(1);
  });

  it('Publish branch shown without upstream', async () => {
    const { settle, q, click, buttonByText } = setup(status({ upstream: null, base: 'master', ahead: 3 }), commits(3));
    await settle();
    await click(buttonByText('Publish branch'));
    expect(q('.confirm')?.textContent).toContain('Publish master to origin/master with 3 commits?');
  });

  it('push is disabled when nothing is ahead', async () => {
    const { settle, buttonByText } = setup(status({ ahead: 0 }), commits(0));
    await settle();
    expect((buttonByText('Push') as HTMLButtonElement).disabled).toBe(true);
  });

  it('Escape cancels a confirm first, then closes', async () => {
    const { settle, q, click, buttonByText, fixture, el } = setup();
    await settle();
    const closed = vi.fn();
    fixture.componentInstance.close.subscribe(closed);
    const esc = () => el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await click(buttonByText('Push ↑18'));
    esc();
    await settle();
    expect(q('.confirm')).toBeNull();
    expect(closed).not.toHaveBeenCalled();
    esc();
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it('shows a message for a non-repo', async () => {
    const { settle, el } = setup(null);
    await settle();
    expect(el.textContent).toContain('not a git repository');
  });

  it('autoPush shows the confirm after loading', async () => {
    TestBed.resetTestingModule();
    const api = {
      gitStatus: vi.fn(async () => status()),
      gitLog: vi.fn(async () => commits(18)),
      gitFileDiff: vi.fn(),
      gitCommit: vi.fn(),
      gitPush: vi.fn(),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const f = TestBed.createComponent(GitPanelComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.componentRef.setInput('autoPush', true);
    f.detectChanges();
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      f.detectChanges();
    }
    expect((f.nativeElement as HTMLElement).querySelector('.confirm')?.textContent).toContain('Push 18 commits');
    expect(api.gitPush).not.toHaveBeenCalled();
  });

  it('is keyboard reachable: native buttons, checkboxes and labels', async () => {
    const { settle, qa } = setup();
    await settle();
    expect(qa('.file-btn').every((b) => b.tagName === 'BUTTON')).toBe(true);
    expect(qa<HTMLInputElement>('.file-box').every((b) => b.type === 'checkbox' && !!b.getAttribute('aria-label'))).toBe(true);
    expect(qa('[role="tab"]')).toHaveLength(2);
  });
});
