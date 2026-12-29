import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitLogDto, type GitStatusDto, type LastCommitDto } from '../api.service';
import { GitBarComponent } from './git-bar.component';
import { GitViewService } from './git-view.service';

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
const commits = (n: number): GitLogDto => ({
  total: n,
  commits: Array.from({ length: Math.min(n, 18) }, (_, i) => ({ hash: `h${i}`, short: `s${i}`, subject: `subject ${i}`, author: 'Sam', timeSecs: 1 })),
});

const last = (over: Partial<LastCommitDto> = {}): LastCommitDto => ({
  hash: 'abc123full', short: 'abc123', subject: 'feat: last one', message: 'feat: last one', timeSecs: 1, pushed: false, merge: false, undoable: true, ...over,
});

function setup(st: GitStatusDto | null = status(), log: GitLogDto = commits(18), autoPush = false, lastCommit: LastCommitDto | null = last()) {
  const api = {
    gitLastCommit: vi.fn(async (_w: string) => (lastCommit ? structuredClone(lastCommit) : null)),
    gitUndoCommit: vi.fn(async (_w: string, _h: string) => ({ message: 'feat: last one', paths: ['src/a.ts', 'src/b.ts'] })),
    gitRedoCommit: vi.fn(async (_w: string, _h: string) => undefined as void),
    gitSwitchBranch: vi.fn(async (_w: string, _n: string, _c: boolean) => undefined as void),
    gitLog: vi.fn(async (_w: string, _n: number) => structuredClone(log)),
    gitPush: vi.fn(async (_w: string) => ({ pushed: 18, upstream: 'origin/master' })),
    gitFetch: vi.fn(async (_w: string) => undefined as void),
    gitPull: vi.fn(async (_w: string) => 2),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const fixture = TestBed.createComponent(GitBarComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.componentRef.setInput('status', st);
  fixture.componentRef.setInput('autoPush', autoPush);
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      fixture.detectChanges();
    }
  };
  const q = <T extends Element = HTMLElement>(sel: string) => el.querySelector<T>(sel);
  const buttonByText = (t: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim().startsWith(t));
  const click = async (b: HTMLElement) => {
    b.click();
    await settle();
  };
  return { api, fixture, el, settle, q, buttonByText, click };
}

describe('GitBarComponent', () => {
  it('shows branch, counts and upstream', async () => {
    const { settle, el } = setup(status({ behind: 1, ahead: 3 }));
    await settle();
    expect(el.textContent).toContain('master');
    expect(el.textContent).toContain('↑3 ↓1');
    expect(el.textContent).toContain('origin/master');
  });

  it('Push asks first and lists the subjects, then pushes', async () => {
    const { api, settle, q, click, buttonByText } = setup(status(), commits(18));
    await settle();
    await click(buttonByText('Push ↑18')!);
    expect(api.gitPush).not.toHaveBeenCalled();
    expect(q('.confirm')?.textContent).toContain('Push 18 commits from master to origin/master?');
    expect(q('.confirm')?.textContent).toContain('subject 0');
    expect(q('.confirm')?.textContent).toContain('and 13 more');
    await click(q<HTMLButtonElement>('.confirm .go')!);
    expect(api.gitPush).toHaveBeenCalledWith('w1');
    expect(q('.confirm')).toBeNull();
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'ok', text: 'Pushed 18 commits to origin/master.' });
  });

  it('Cancel does not call gitPush', async () => {
    const { api, settle, q, click, buttonByText } = setup();
    await settle();
    await click(buttonByText('Push ↑18')!);
    await click(buttonByText('Cancel')!);
    expect(q('.confirm')).toBeNull();
    expect(api.gitPush).not.toHaveBeenCalled();
  });

  it('Escape cancels the confirm', async () => {
    const { settle, q, click, buttonByText, el } = setup();
    await settle();
    await click(buttonByText('Push ↑18')!);
    el.querySelector('.confirm')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(q('.confirm')).toBeNull();
  });

  it("push error shows git's message", async () => {
    const { api, settle, q, click, buttonByText } = setup();
    await settle();
    api.gitPush.mockRejectedValueOnce('! [rejected] master -> master (non-fast-forward)');
    await click(buttonByText('Push ↑18')!);
    await click(q<HTMLButtonElement>('.confirm .go')!);
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'err' });
    expect(TestBed.inject(GitViewService).note()!.text).toContain('non-fast-forward');
  });

  it('Publish when there is no upstream', async () => {
    const { settle, q, click, buttonByText } = setup(status({ upstream: null, base: 'master', ahead: 3 }), commits(3));
    await settle();
    await click(buttonByText('Publish branch')!);
    expect(q('.confirm')?.textContent).toContain('Publish master to origin/master with 3 commits?');
    expect(q('.confirm .go')?.textContent).toContain('Publish');
  });

  it('Push is disabled when nothing is ahead', async () => {
    const { settle, buttonByText } = setup(status({ ahead: 0 }), commits(0));
    await settle();
    expect(buttonByText('Push')!.disabled).toBe(true);
  });

  it('Pull is hidden when not behind, and pulls when behind', async () => {
    const a = setup(status({ behind: 0 }));
    await a.settle();
    expect(a.buttonByText('Pull')).toBeFalsy();
    TestBed.resetTestingModule();
    const b = setup(status({ behind: 2, ahead: 0 }));
    await b.settle();
    await b.click(b.buttonByText('Pull ↓2')!);
    expect(b.api.gitPull).toHaveBeenCalledWith('w1');
    expect(TestBed.inject(GitViewService).note()?.text).toBe('Pulled 2 commits.');
  });

  it('Fetch fetches and shows when', async () => {
    const { settle, api, click, buttonByText, el } = setup();
    await settle();
    await click(buttonByText('Fetch')!);
    expect(api.gitFetch).toHaveBeenCalledWith('w1');
    expect(buttonByText('Fetch')!.title).toBe('fetched just now');
    expect(el.textContent).not.toContain('fetched');
  });

  it('buttons are disabled while a git action runs', async () => {
    const { settle, buttonByText, fixture } = setup();
    await settle();
    TestBed.inject(GitViewService).busy.set('commit');
    fixture.detectChanges();
    expect(buttonByText('Push ↑18')!.disabled).toBe(true);
    expect(buttonByText('Fetch')!.disabled).toBe(true);
  });

  it('autoPush opens the confirm', async () => {
    const { api, settle, q } = setup(status(), commits(18), true);
    await settle();
    expect(q('.confirm')?.textContent).toContain('Push 18 commits');
    expect(api.gitPush).not.toHaveBeenCalled();
  });

  it('close emits closed', async () => {
    const { settle, q, fixture } = setup();
    await settle();
    const closed = vi.fn();
    fixture.componentInstance.closed.subscribe(closed);
    q<HTMLButtonElement>('.x')!.click();
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it('Undo is disabled with a reason when the last commit is pushed', async () => {
    const { settle, buttonByText } = setup(status(), commits(18), false, last({ pushed: true, undoable: false }));
    await settle();
    const b = buttonByText('↶')!;
    expect(b.disabled).toBe(true);
    expect(b.title).toBe('Already pushed');
    expect(buttonByText('↷')!.disabled).toBe(true);
    expect(buttonByText('↷')!.title).toBe('Nothing to redo');
  });

  it('Undo then Redo round-trips through the strip', async () => {
    const { api, settle, click, buttonByText } = setup();
    await settle();
    const svc = TestBed.inject(GitViewService);
    await click(buttonByText('↶')!);
    expect(api.gitUndoCommit).toHaveBeenCalledWith('w1', 'abc123full');
    expect(svc.undone()?.hash).toBe('abc123full');
    expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Undid abc123. 2 files back to uncommitted.', action: { label: 'Redo' } });
    expect(buttonByText('↷')!.disabled).toBe(false);
    await click(buttonByText('↷')!);
    expect(api.gitRedoCommit).toHaveBeenCalledWith('w1', 'abc123full');
    expect(svc.undone()).toBeNull();
    // The sticky Undid note is replaced by a plain, self-clearing result.
    expect(svc.note()).toEqual({ kind: 'ok', text: 'Redid abc123.', action: undefined });
  });

  it('Branch opens the new-branch popover', async () => {
    const { settle, click, buttonByText } = setup();
    await settle();
    await click(buttonByText('Branch')!);
    expect(TestBed.inject(GitViewService).newBranch()).toMatchObject({ from: null });
  });

  it('buttons keep their labels while busy and the busy line shows', async () => {
    const { settle, buttonByText, fixture, q } = setup(status({ behind: 2 }));
    await settle();
    expect(q('.busy')).toBeNull();
    const svc = TestBed.inject(GitViewService);
    svc.busy.set('push');
    fixture.detectChanges();
    expect(q('.busy')).not.toBeNull();
    expect(buttonByText('Push ↑18')).toBeTruthy();
    expect(buttonByText('Pull ↓2')).toBeTruthy();
    svc.busy.set(null);
    svc.fetching.set(true);
    fixture.detectChanges();
    expect(q('.busy')).not.toBeNull();
    expect(buttonByText('Fetch')).toBeTruthy();
    expect(fixture.nativeElement.textContent).not.toContain('Fetching');
  });

  it('a push, pull or fetch keeps an unrelated ok note but clears an error', async () => {
    const { settle, click, buttonByText } = setup(status({ behind: 1 }));
    await settle();
    const svc = TestBed.inject(GitViewService);
    svc.say('Deleted branch x.', { label: 'Undo', run: () => {} }, true);
    await click(buttonByText('Fetch')!);
    expect(svc.note()?.text).toBe('Deleted branch x.');
    svc.fail('boom');
    await click(buttonByText('Fetch')!);
    expect(svc.note()).toBeNull();
  });

  it('the branch button opens the switcher', async () => {
    const { settle, click, q } = setup();
    await settle();
    expect(q('hmx-git-switcher .sw')).toBeNull();
    await click(q<HTMLButtonElement>('.bname')!);
    expect(q('hmx-git-switcher .sw')).not.toBeNull();
  });

  describe('⋯ menu (narrow bar)', () => {
    const rows = (el: HTMLElement) => Array.from(el.querySelectorAll<HTMLButtonElement>('hmx-git-more [role=menuitem]'));

    it('has Undo, Redo and New branch, disabled as the buttons are', async () => {
      const { settle, q, el, click } = setup();
      await settle();
      await click(q('hmx-git-more .ib')!);
      expect(rows(el).map((b) => [b.textContent!.trim(), b.disabled])).toEqual([['↶ Undo', false], ['↷ Redo', true], ['New branch…', false]]);
    });

    it('undoes from the menu and closes it', async () => {
      const { settle, q, el, click, api } = setup();
      await settle();
      await click(q('hmx-git-more .ib')!);
      await click(rows(el)[0]);
      expect(api.gitUndoCommit).toHaveBeenCalledWith('w1', 'abc123full');
      expect(rows(el)).toEqual([]);
    });

    it('asks for a new branch from the menu', async () => {
      const { settle, q, el, click } = setup();
      await settle();
      const ask = vi.spyOn(TestBed.inject(GitViewService), 'askNewBranch');
      await click(q('hmx-git-more .ib')!);
      await click(rows(el)[2]);
      expect(ask).toHaveBeenCalledWith(null, q('hmx-git-more'));
    });
  });
});
