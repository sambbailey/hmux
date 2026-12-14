import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitFileDiffDto, type GitFileDto, type GitStatusDto, type LastCommitDto } from '../api.service';
import { GitChangesComponent } from './git-changes.component';
import { GitViewService } from './git-view.service';

const file = (path: string, over: Partial<GitFileDto> = {}): GitFileDto => {
  const i = path.lastIndexOf('/');
  return { path, dir: i < 0 ? '' : path.slice(0, i), name: path.slice(i + 1), status: 'modified', added: 2, removed: 1, tracked: true, origPath: null, ...over };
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

function setup(st: GitStatusDto | null = status()) {
  const api = {
    gitStatus: vi.fn(async (_w: string) => structuredClone(st)),
    gitFileDiff: vi.fn(async (_w: string, _p: string) => diffOf()),
    gitCommit: vi.fn(async (_w: string, _p: string[], _m: string) => undefined as void),
    gitPush: vi.fn(async (_w: string) => ({ pushed: 1, upstream: 'origin/master' })),
    gitLastCommit: vi.fn(async (_w: string): Promise<LastCommitDto | null> => structuredClone(lastCommit)),
    gitUndoCommit: vi.fn(async (_w: string, _h: string) => ({ message: 'feat: last one', paths: ['src/a.ts'] })),
    gitRedoCommit: vi.fn(async (_w: string, _h: string) => undefined as void),
    gitAmend: vi.fn(async (_w: string, _p: string[], _m: string) => undefined as void),
    gitSuggestMessage: vi.fn(async (_w: string, _p: string[], _c: string | null) => 'feat: drafted by claude'),
    boardState: vi.fn(async (_w: string) => ({ tickets: [] })),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const fixture = TestBed.createComponent(GitChangesComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 4; i++) {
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
  const buttonByText = (t: string) => qa<HTMLButtonElement>('button').find((b) => b.textContent!.trim().startsWith(t) || b.getAttribute('aria-label') === t)!;
  const type = async (v: string) => {
    const ta = q<HTMLTextAreaElement>('.msg')!;
    ta.value = v;
    ta.dispatchEvent(new Event('input'));
    await settle();
  };
  return { api, fixture, el, settle, q, qa, click, buttonByText, type };
}

describe('GitChangesComponent', () => {
  beforeEach(() => {
    lastCommit = null;
  });

  it('groups Tracked and Untracked with counts', async () => {
    const { settle, qa } = setup();
    await settle();
    expect(qa('.ghead').map((g) => g.textContent!.replace(/\s+/g, ''))).toEqual(['Tracked2+4−2', 'Untracked1']);
    const rows = qa('.file');
    expect(rows).toHaveLength(3);
    expect(rows[0].textContent).toContain('a.ts');
    expect(rows[0].textContent).toContain('+2');
    expect(rows[0].textContent).toContain('−1');
    expect(rows[2].textContent).toContain('new.md');
    expect(rows[2].querySelector('.add')).toBeNull();
  });

  it('clicking a file row expands its diff inline, clicking again collapses it', async () => {
    const { api, settle, qa, q, click } = setup();
    await settle();
    await click(qa('.fbtn')[0]);
    expect(api.gitFileDiff).toHaveBeenCalledWith('w1', 'src/a.ts');
    expect(qa('.fdiff')).toHaveLength(1);
    expect(qa('.file')[0].nextElementSibling?.classList).toContain('fdiff');
    const rows = qa('.fdiff .row');
    expect(rows.some((r) => r.classList.contains('add') && r.textContent!.includes('TWO'))).toBe(true);
    expect(rows.some((r) => r.classList.contains('del') && r.textContent!.includes('two'))).toBe(true);
    // One at a time.
    await click(qa('.fbtn')[1]);
    expect(qa('.fdiff')).toHaveLength(1);
    expect(qa('.file')[1].nextElementSibling?.classList).toContain('fdiff');
    await click(qa('.fbtn')[1]);
    expect(q('.fdiff')).toBeNull();
  });

  it('shows notes for binary and too large files', async () => {
    const { api, settle, qa, q, click } = setup();
    await settle();
    api.gitFileDiff.mockResolvedValueOnce(diffOf({ binary: true, oldText: null, newText: null }));
    await click(qa('.fbtn')[0]);
    expect(q('.fdiff')?.textContent).toContain('Binary file');
    api.gitFileDiff.mockResolvedValueOnce(diffOf({ tooLarge: true, oldText: null, newText: null }));
    await click(qa('.fbtn')[1]);
    expect(q('.fdiff')?.textContent).toContain('Too large');
  });

  it('tracked start checked, untracked unchecked, group checkbox toggles all', async () => {
    const { settle, qa, q, click } = setup();
    await settle();
    const boxes = () => qa<HTMLInputElement>('.fbox').map((b) => b.checked);
    expect(boxes()).toEqual([true, true, false]);
    expect(q('.split .main')?.textContent).toContain('Commit 2 files');
    await click(q('[data-group="tracked"]')!);
    expect(boxes()).toEqual([false, false, false]);
    await click(q('[data-group="untracked"]')!);
    expect(boxes()).toEqual([false, false, true]);
    await click(q('[data-group="tracked"]')!);
    expect(boxes()).toEqual([true, true, true]);
    expect(q('.split .main')?.textContent).toContain('Commit 3 files');
  });

  it('commit button disabled until message and selection', async () => {
    const { settle, q, qa, click, type } = setup();
    await settle();
    const btn = () => q<HTMLButtonElement>('.split .main')!;
    expect(btn().disabled).toBe(true);
    await type('hello');
    expect(btn().disabled).toBe(false);
    await click(q('[data-group="tracked"]')!);
    expect(qa<HTMLInputElement>('.fbox').every((b) => !b.checked)).toBe(true);
    expect(btn().disabled).toBe(true);
  });

  it('commit calls gitCommit with the checked paths and clears the message', async () => {
    const { api, settle, q, click, type, fixture } = setup();
    await settle();
    const changed = vi.fn();
    fixture.componentInstance.changed.subscribe(changed);
    await type('  fix things  ');
    api.gitStatus.mockClear();
    await click('.split .main');
    expect(api.gitCommit).toHaveBeenCalledWith('w1', ['src/a.ts', 'b.ts'], '  fix things  ');
    expect(api.gitStatus.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('');
    expect(changed).toHaveBeenCalledTimes(1);
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'ok', text: 'Committed 2 files.' });
  });

  it('commit error is shown and the message is kept', async () => {
    const { api, settle, q, click, type } = setup();
    await settle();
    api.gitCommit.mockRejectedValueOnce('pre-commit hook failed: lint says no');
    await type('msg');
    await click('.split .main');
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'err' });
    expect(TestBed.inject(GitViewService).note()!.text).toContain('lint says no');
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('msg');
  });

  it('commit drops a checked file that vanished instead of failing the rest', async () => {
    const { api, settle, click, type } = setup();
    await settle();
    await type('msg');
    api.gitStatus.mockResolvedValue(status({ files: [file('b.ts')] }));
    await click('.split .main');
    expect(api.gitCommit).toHaveBeenCalledWith('w1', ['b.ts'], 'msg');
  });

  it('the commit button keeps its label while busy', async () => {
    const { settle, q, type, fixture } = setup();
    await settle();
    await type('msg');
    const before = q<HTMLButtonElement>('.split .main')!.textContent!.trim();
    TestBed.inject(GitViewService).busy.set('commit');
    fixture.detectChanges();
    const b = q<HTMLButtonElement>('.split .main')!;
    expect(b.disabled).toBe(true);
    expect(b.textContent!.trim()).toBe(before);
  });

  it('uses the shared busy state', async () => {
    const { settle, q, type, fixture } = setup();
    await settle();
    await type('msg');
    TestBed.inject(GitViewService).busy.set('push');
    fixture.detectChanges();
    expect(q<HTMLButtonElement>('.split .main')!.disabled).toBe(true);
  });

  it('clean tree hides the commit form and says Nothing to commit above the Last row', async () => {
    lastCommit = last();
    const { q, settle } = setup(status({ files: [] }));
    await settle();
    expect(q('.msg')).toBeNull();
    expect(q('.split')).toBeNull();
    const clean = q('.clean')!;
    expect(clean.textContent).toBe('Nothing to commit');
    expect(clean.compareDocumentPosition(q('.last')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('a failed first load shows the error, not Nothing to commit', async () => {
    const { api, q, settle, fixture } = setup(null);
    api.gitStatus.mockRejectedValue(new Error('status boom'));
    await fixture.componentInstance.reload();
    await settle();
    expect(q('.clean')).toBeNull();
    expect(q('.note.err')!.textContent).toContain('status boom');
  });

  it('clean tree: Amend last brings the form back with the last message, and amends with no paths', async () => {
    lastCommit = last();
    const { api, q, settle, click, type } = setup(status({ files: [] }));
    await settle();
    await click('.last .link:not([title^="Take"])');
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('feat: last one');
    await type('feat: reworded');
    await click('.split .main');
    expect(api.gitAmend).toHaveBeenCalledWith('w1', [], 'feat: reworded');
  });

  it('shows the last commit with Undo, and Undo then Redo round-trips', async () => {
    lastCommit = last();
    const { settle, q, api, buttonByText, click } = setup();
    await settle();
    expect(q('.last')!.textContent).toContain('feat: last one');
    expect(q('.last')!.textContent).toContain('abc123');
    await click(buttonByText('Undo'));
    expect(api.gitUndoCommit).toHaveBeenCalledWith('w1', 'abc123full');
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'ok', text: 'Undid abc123. 1 file back to uncommitted.', action: { label: 'Redo' } });
    expect(TestBed.inject(GitViewService).undone()?.hash).toBe('abc123full');
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('feat: last one');
    TestBed.inject(GitViewService).note()!.action!.run();
    await settle();
    expect(api.gitRedoCommit).toHaveBeenCalledWith('w1', 'abc123full');
    expect(TestBed.inject(GitViewService).undone()).toBeNull();
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('');
  });

  it('an undo done elsewhere (the top bar) fills the empty message', async () => {
    lastCommit = last();
    const { settle, q } = setup();
    await settle();
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('');
    TestBed.inject(GitViewService).undone.set({ message: 'feat: last one', paths: ['src/a.ts'], hash: 'abc123full', short: 'abc123' });
    await settle();
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('feat: last one');
  });

  it('an undo done elsewhere (the top bar) re-checks the undone files', async () => {
    lastCommit = last();
    const { settle, qa } = setup();
    await settle();
    const checked = () => qa<HTMLInputElement>('.fbox').filter((c) => c.checked).map((c) => c.getAttribute('aria-label'));
    expect(checked()).not.toContain('Include notes/new.md');
    TestBed.inject(GitViewService).undone.set({ message: 'feat: last one', paths: ['notes/new.md'], hash: 'abc123full', short: 'abc123' });
    await settle();
    expect(checked()).toContain('Include notes/new.md');
  });

  it('a commit refreshes the last commit the bar Undo reads', async () => {
    const { settle, api, click, buttonByText, type } = setup();
    await settle();
    const svc = TestBed.inject(GitViewService);
    expect(svc.lastCommit()).toBeNull();
    lastCommit = last();
    await type('fix things');
    await click(buttonByText('Commit'));
    expect(api.gitCommit).toHaveBeenCalled();
    expect(svc.lastCommit()?.undoable).toBe(true);
  });

  it('Redo stays reachable after 8 s, and the Last row returns once the note is replaced', async () => {
    lastCommit = last();
    const { settle, q, buttonByText, click, fixture } = setup();
    await settle();
    await click(buttonByText('Undo'));
    const svc = TestBed.inject(GitViewService);
    expect(q('.last')).toBeNull();
    await new Promise((r) => setTimeout(r, 0));
    expect(svc.note()?.action?.label).toBe('Redo');
    svc.say('Something else.');
    fixture.detectChanges();
    expect(q('.last')).not.toBeNull();
  });

  it('a failing background refresh shows inline and leaves the strip alone', async () => {
    const { settle, q, api, fixture } = setup();
    await settle();
    const svc = TestBed.inject(GitViewService);
    svc.say('Committed 2 files.');
    api.gitStatus.mockRejectedValueOnce(new Error('git exploded'));
    window.dispatchEvent(new Event('focus'));
    await settle();
    expect(q('.note.err')!.textContent).toContain('git exploded');
    expect(svc.note()?.text).toBe('Committed 2 files.');
    window.dispatchEvent(new Event('focus'));
    await settle();
    fixture.detectChanges();
    expect(q('.note.err')).toBeNull();
  });

  it('pushed commits show "pushed" and no Undo; Amend is disabled', async () => {
    lastCommit = last({ pushed: true, undoable: false });
    const { settle, q, qa, click, type } = setup();
    await settle();
    expect(q('.last')!.textContent).toContain('pushed');
    expect(qa('.last button').length).toBe(0);
    await type('fix: x');
    await click('.split .more');
    const amend = qa<HTMLButtonElement>('.cmenu .mi').find((b) => b.textContent!.includes('Amend'))!;
    expect(amend.disabled).toBe(true);
  });

  it('✻ Write with Claude drafts a message from the checked files', async () => {
    const { settle, q, api, click } = setup();
    await settle();
    expect(q('.claude')!.textContent!.trim()).toBe('✻');
    expect(q('.claude')!.getAttribute('aria-label')).toBe('Write with Claude');
    await click('.claude');
    expect(api.gitSuggestMessage).toHaveBeenCalledWith('w1', expect.arrayContaining(['src/a.ts', 'b.ts']), null);
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('feat: drafted by claude');
    expect(q('.claude')!.getAttribute('aria-label')).toBe('Rewrite with Claude');
  });

  it('Escape stops writing and discards the draft', async () => {
    const { settle, q, api, el, fixture } = setup();
    let resolve!: (v: string) => void;
    api.gitSuggestMessage.mockImplementationOnce(() => new Promise<string>((r) => (resolve = r)));
    await settle();
    q<HTMLButtonElement>('.claude')!.click();
    fixture.detectChanges();
    expect(q('.shim')).toBeTruthy();
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(q('.shim')).toBeNull();
    resolve('late');
    await settle();
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('');
  });

  it('Commit and push commits then pushes without asking', async () => {
    const { settle, api, click, qa, type } = setup();
    await settle();
    await type('fix: things');
    await click('.split .more');
    await click(qa<HTMLButtonElement>('.cmenu .mi').find((b) => b.textContent!.includes('Commit and push'))!);
    expect(api.gitCommit).toHaveBeenCalled();
    expect(api.gitPush).toHaveBeenCalledWith('w1');
  });

  it('Amend last commit prefills the message and calls gitAmend', async () => {
    lastCommit = last();
    const { settle, api, click, qa, q, buttonByText } = setup();
    await settle();
    await click('.split .more');
    await click(qa<HTMLButtonElement>('.cmenu .mi').find((b) => b.textContent!.includes('Amend last commit'))!);
    expect(q<HTMLTextAreaElement>('.msg')!.value).toBe('feat: last one');
    expect(q('.split .main')!.textContent).toContain('Amend with');
    await click('.split .main');
    expect(api.gitAmend).toHaveBeenCalledWith('w1', expect.any(Array), 'feat: last one');
    expect(api.gitCommit).not.toHaveBeenCalled();
    expect(buttonByText('Cancel amend')).toBeFalsy();
  });

  it('the commit menu is disabled when nothing in it can be done', async () => {
    lastCommit = last({ merge: true, undoable: false });
    const { settle, q, type } = setup(status({ files: [status().files[0]] }));
    await settle();
    expect(q<HTMLButtonElement>('.split .more')!.disabled).toBe(true);
    await type('msg');
    expect(q<HTMLButtonElement>('.split .more')!.disabled).toBe(false);
  });

  it('a clean tree has no commit menu at all, even when the last commit could be amended', async () => {
    lastCommit = last();
    const { settle, q } = setup(status({ files: [] }));
    await settle();
    expect(q('.split')).toBeNull();
  });

  it('is keyboard reachable: native buttons and labelled checkboxes', async () => {
    const { settle, qa } = setup();
    await settle();
    expect(qa('.fbtn').every((b) => b.tagName === 'BUTTON')).toBe(true);
    expect(qa<HTMLInputElement>('.fbox').every((b) => b.type === 'checkbox' && !!b.getAttribute('aria-label'))).toBe(true);
  });
});
