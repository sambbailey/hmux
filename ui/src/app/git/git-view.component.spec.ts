import { TestBed } from '@angular/core/testing';
import { afterEach, beforeEach, vi } from 'vitest';
import { GraphCommitDto, GraphDto, HmuxApi, TicketDto } from '../api.service';
import { PaneClipboard } from '../clipboard';
import { GitViewComponent } from './git-view.component';
import { GitViewService } from './git-view.service';

const H = (n: number) => n.toString(16).padStart(40, '0');
const commit = (n: number, parents: number[], subject: string, extra: Partial<GraphCommitDto> = {}): GraphCommitDto => ({
  hash: H(n), short: H(n).slice(-7), parents: parents.map(H), subject, author: 'Sam Bailey', timeSecs: 1, refs: [], tags: [], head: false, ...extra,
});

const GRAPH: GraphDto = {
  defaultBranch: 'master',
  more: false,
  commits: [
    commit(1, [3], 'Refresh cached log', { refs: ['hmux/t-35-prefetch'] }),
    commit(2, [3], 'T-39: notification opens the ticket', { refs: ['master', 'origin/master'], head: true }),
    commit(3, [], 'Initial commit', { tags: ['v1'] }),
  ],
  branches: [
    { name: 'master', hash: H(2), remote: false, current: true, upstream: 'origin/master', ahead: 0, behind: 0, timeSecs: 2 },
    { name: 'hmux/t-35-prefetch', hash: H(1), remote: false, current: false, upstream: null, ahead: 1, behind: 1, timeSecs: 1 },
    { name: 'origin/master', hash: H(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 2 },
  ],
  tags: [{ name: 'v1', hash: H(3), timeSecs: 1 }],
};

const ticket = (id: number, branch: string | null, title: string): TicketDto =>
  ({ id, title, state: 'in_progress', branch } as unknown as TicketDto);

async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  for (let i = 0; i < 3; i++) {
    await f.whenStable();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  }
}

async function setup(opts: { dirty?: boolean; graph?: GraphDto | null; tickets?: TicketDto[] } = {}) {
  const api = {
    gitGraph: vi.fn(async () => (opts.graph === undefined ? GRAPH : opts.graph)),
    gitStatus: vi.fn(async () => ({ branch: 'master', detached: false, upstream: 'origin/master', base: 'origin/master', ahead: 0, behind: 0, files: opts.dirty ? [{ path: 'a', dir: '', name: 'a', status: 'modified', added: 1, removed: 0, tracked: true, origPath: null }] : [] })),
    gitLog: vi.fn(async () => ({ commits: [], total: 0 })),
    gitCommitFiles: vi.fn(async () => [{ path: 'src/a.ts', status: 'M', old: 'x\n', new: 'y\n' }]),
    gitFileDiff: vi.fn(async (_w: string, _p: string) => ({ oldText: 'one\n', newText: 'one\ntwo\n', binary: false, tooLarge: false })),
    gitDeleteBranches: vi.fn(async (_w: string, names: string[]) => names.map((name) => ({ name, hash: H(9) as string | null, error: null as string | null }))),
    gitRestoreBranch: vi.fn(async () => undefined),
    gitLastCommit: vi.fn(async (_w: string) => null),
    gitSwitchBranch: vi.fn(async (_w: string, _n: string, _c: boolean) => undefined),
    gitUndoCommit: vi.fn(async (_w: string, _h: string) => ({ message: 'T-39: m', paths: ['a'] })),
    gitFetch: vi.fn(async () => undefined),
    gitMergePreview: vi.fn(async (_w: string, source: string) => ({ source, target: 'master', commits: 2, fastForward: false })),
    gitMergeBranch: vi.fn(async (_w: string, _s: string) => ({ conflicts: [] as string[] })),
    gitMergeStatus: vi.fn(async (_w: string) => null as string[] | null),
    gitMergeAbort: vi.fn(async (_w: string) => undefined),
    gitRenameBranch: vi.fn(async (_w: string, _o: string, _n: string) => undefined),
    gitDeleteRemoteBranch: vi.fn(async (_w: string, _n: string) => undefined),
    boardState: vi.fn(async () => ({ tickets: opts.tickets ?? [ticket(35, 'hmux/t-35-prefetch', 'Prefetch git log'), ticket(39, null, 'Notification opens ticket')] })),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const svc = TestBed.inject(GitViewService);
  const f = TestBed.createComponent(GitViewComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.detectChanges();
  await flush(f);
  return { f, el: f.nativeElement as HTMLElement, api, svc };
}

describe('GitViewComponent', () => {
  it('switching workspace clears the per-workspace service state', async () => {
    const { f, svc } = await setup();
    svc.undone.set({ message: 'm', paths: ['a'], hash: 'h', short: 's' });
    svc.say('Undid s.');
    svc.newBranch.set({ from: null, x: 1, y: 1 });
    svc.stashes.set([{ hash: 'x', name: 'stash@{0}' } as never]);
    svc.dropAsk.set({ hash: 'x', name: 'stash@{0}' } as never);
    f.componentRef.setInput('workspaceId', 'w2');
    f.detectChanges();
    await flush(f);
    expect(svc.undone()).toBeNull();
    expect(svc.note()).toBeNull();
    expect(svc.newBranch()).toBeNull();
    expect(svc.stashes()).toEqual([]);
    expect(svc.dropAsk()).toBeNull();
  });

  it('a failed load shows in the pane, not the strip', async () => {
    const { f, el, api, svc } = await setup();
    api.gitGraph.mockRejectedValue(new Error('bad repo'));
    f.componentInstance['graph'].set(null);
    svc.say('Pulled 1 commit.');
    await f.componentInstance['reload']();
    await flush(f);
    expect(el.querySelector('section.main .empty.err')!.textContent).toContain('bad repo');
    expect(svc.note()?.text).toBe('Pulled 1 commit.');
  });

  it('lists every commit with a graph, refs and ticket numbers', async () => {
    const { el } = await setup();
    const rows = [...el.querySelectorAll('.crow:not(.working)')];
    expect(rows.map((r) => r.querySelector('.subj')!.textContent)).toEqual(['Refresh cached log', 'T-39: notification opens the ticket', 'Initial commit']);
    expect(rows[0].querySelector('.ref')!.textContent).toBe('T-35');
    expect(rows[0].querySelector('.tk')!.textContent).toBe('T-35');
    expect(rows[1].querySelector('.tk')!.textContent).toBe('T-39');
    expect(rows[1].querySelector('.ref.remote')!.textContent).toBe('origin/master');
    expect(rows[2].querySelector('.ref.tag')!.textContent).toBe('v1');
    expect(rows.every((r) => r.querySelector('svg.g circle'))).toBe(true);
  });

  it('names a sub-task’s branch T-<epic>.<n> everywhere', async () => {
    const subTask = { ...ticket(35, 'hmux/t-35-prefetch', 'Prefetch git log'), parentId: 30, subtaskIndex: 1 };
    const { f, el } = await setup({ tickets: [subTask] });
    const row = el.querySelector('.crow:not(.working)')!;
    expect(row.querySelector('.ref')!.textContent).toBe('T-30.1');
    expect(row.querySelector('.tk')!.textContent).toBe('T-30.1');
    expect(el.querySelector('.branches')!.textContent).toContain('T-30.1');
    (row as HTMLElement).click();
    await flush(f);
    expect(el.querySelector('.tchip')!.textContent).toContain('T-30.1');
  });

  it('names ticket branches by ticket in the sidebar', async () => {
    const { el } = await setup();
    const side = el.querySelector('.branches')!;
    const heads = [...side.querySelectorAll('.sh .shn')].map((h) => h.textContent);
    expect(heads).toEqual(['Local', 'Remote', 'Tags']);
    const t = [...side.querySelectorAll('.br')].find((b) => b.textContent!.includes('T-35'))!;
    expect(t.textContent).toContain('In progress');
    expect(t.textContent).toContain('↑1 ↓1');
  });

  it('opens as one screen: bar, branches, history and the changes pane; no tabs', async () => {
    const { el } = await setup({ dirty: true });
    expect(el.querySelector('[role="tablist"]')).toBeNull();
    expect(el.querySelector('hmx-git-bar')).toBeTruthy();
    expect([...el.querySelectorAll('nav.branches .sh .shn')].map((h) => h.textContent)).toEqual(['Local', 'Remote', 'Tags']);
    expect(el.querySelector('.crow.sel')!.classList).toContain('working');
    expect(el.querySelector('aside.detail hmx-git-changes')).toBeTruthy();
    expect(el.textContent).not.toContain('Stashes');
    expect(el.textContent).not.toContain('All branches');
  });

  it('picking a commit row swaps the detail to its files', async () => {
    const { f, el, api } = await setup();
    (el.querySelectorAll('.crow:not(.working)')[1] as HTMLElement).click();
    await flush(f);
    expect(api.gitCommitFiles).toHaveBeenCalledWith('w1', H(2));
    expect(el.querySelector('aside.detail hmx-git-changes')).toBeNull();
    (el.querySelectorAll('.crow:not(.working)')[0] as HTMLElement).click();
    await flush(f);
    expect(el.querySelector('.dt')!.textContent).toBe('Refresh cached log');
    expect(el.querySelector('.detail hmx-git-files .fbtn')!.getAttribute('data-path')).toBe('src/a.ts');
    expect(el.querySelector('.detail .ln')).toBeNull();
    expect(el.querySelector('.tchip')!.textContent).toContain('Prefetch git log');
  });

  it('opening a commit file swaps the graph for a wide diff; Esc goes back', async () => {
    const { f, el } = await setup();
    (el.querySelectorAll('.crow:not(.working)')[0] as HTMLElement).click();
    await flush(f);
    (el.querySelector('.detail hmx-git-files .fbtn') as HTMLButtonElement).click();
    await flush(f);
    expect(el.classList).toContain('filemode');
    expect(el.querySelector('hmx-git-diff .path')!.textContent).toBe('src/a.ts');
    const lines = [...el.querySelectorAll('hmx-git-diff .ln')].map((l) => l.textContent!.replace(/\s+/g, ' ').trim());
    expect(lines).toEqual(['1−x', '1+y']);
    expect(el.querySelector('.detail .file.sel')).toBeTruthy();
    el.querySelector('hmx-git-diff .back')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await flush(f);
    expect(el.classList).not.toContain('filemode');
    expect(el.querySelector('hmx-git-diff')).toBeNull();
  });

  it('Esc with focus on the page closes the diff, not the Git screen', async () => {
    const { f, el } = await setup();
    const closed: unknown[] = [];
    f.componentInstance.closed.subscribe((x) => closed.push(x));
    (el.querySelectorAll('.crow:not(.working)')[0] as HTMLElement).click();
    await flush(f);
    (el.querySelector('.detail hmx-git-files .fbtn') as HTMLButtonElement).click();
    await flush(f);
    (document.activeElement as HTMLElement | null)?.blur();
    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    document.body.dispatchEvent(esc);
    await flush(f);
    expect(esc.defaultPrevented).toBe(true);
    expect(el.querySelector('hmx-git-diff')).toBeNull();
    expect(closed).toEqual([]);
  });

  it('an uncommitted file opens its working diff; ‹ History closes it', async () => {
    const { f, el, api } = await setup({ dirty: true });
    await flush(f);
    (el.querySelector('hmx-git-changes .fbtn') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitFileDiff).toHaveBeenCalledWith('w1', 'a');
    expect(el.classList).toContain('filemode');
    expect(el.querySelector('aside.detail hmx-git-changes .file.sel')).toBeTruthy();
    expect([...el.querySelectorAll('hmx-git-diff .ln.a')].map((l) => l.textContent!.replace(/\s+/g, ' ').trim())).toEqual(['2+two']);
    (el.querySelector('hmx-git-diff .back') as HTMLButtonElement).click();
    await flush(f);
    expect(el.querySelector('hmx-git-diff')).toBeNull();
  });

  it('a ticket chip asks to open the ticket', async () => {
    const { f, el } = await setup();
    const got: number[] = [];
    f.componentInstance.openTicket.subscribe((id) => got.push(id));
    (el.querySelectorAll('.crow:not(.working)')[0] as HTMLElement).click();
    await flush(f);
    (el.querySelector('.tchip') as HTMLButtonElement).click();
    expect(got).toEqual([35]);
  });

  it('picks out a branch asked for from a ticket', async () => {
    const { f, el, svc } = await setup();
    svc.focusBranch.set('hmux/t-35-prefetch');
    await flush(f);
    expect(el.querySelector('.crow.sel .subj')!.textContent).toBe('Refresh cached log');
    expect(svc.focusBranch()).toBeNull();
  });

  it('shows uncommitted changes on top as N changed files; picking it brings the changes pane back', async () => {
    const { f, el } = await setup({ dirty: true });
    const first = () => el.querySelector('.crow') as HTMLElement;
    expect(first().classList).toContain('working');
    expect(first().querySelector('.subj')!.textContent).toBe('1 changed file');
    expect(first().querySelector('.when')!.textContent).toBe('now');
    (el.querySelectorAll('.crow')[1] as HTMLElement).click();
    await flush(f);
    expect(el.querySelector('hmx-git-changes')).toBeNull();
    first().click();
    await flush(f);
    expect(el.querySelector('aside.detail hmx-git-changes')).toBeTruthy();
  });

  it('a clean tree still tops the graph with the uncommitted row', async () => {
    const { el } = await setup();
    expect(el.querySelector('.crow.working .subj')!.textContent).toBe('No uncommitted changes');
    expect(el.querySelector('hmx-git-changes')).toBeTruthy();
  });

  describe('detail and loading cleanup', () => {
    it('detail has no Changes row and parents are chips', async () => {
      const { f, el } = await setup();
      (el.querySelectorAll('.crow')[1] as HTMLElement).click();
      await flush(f);
      const dts = [...el.querySelectorAll('.kv dt')].map((d) => d.textContent);
      expect(dts).not.toContain('Changes');
      const chip = el.querySelector('.kv .hmx-tag.mono')!;
      expect(chip.textContent).toBe(H(3).slice(0, 7));
    });

    it('log shows skeleton rows while loading', async () => {
      const { api } = await setup();
      const f2 = TestBed.createComponent(GitViewComponent);
      api.gitGraph.mockImplementation(() => new Promise(() => {}));
      f2.componentRef.setInput('workspaceId', 'w2');
      f2.detectChanges();
      const e2 = f2.nativeElement as HTMLElement;
      expect(e2.querySelectorAll('.skel .sk').length).toBe(8);
      expect(e2.querySelector('section.main')!.textContent).not.toContain('Loading');
    });

    it('the detail says Loading… only after 300 ms', async () => {
      const { f, el, api } = await setup();
      vi.useFakeTimers();
      try {
        api.gitCommitFiles.mockImplementation(() => new Promise(() => {}));
        (el.querySelectorAll('.crow')[2] as HTMLElement).click();
        f.detectChanges();
        await vi.advanceTimersByTimeAsync(100);
        f.detectChanges();
        expect(el.querySelector('.files .pad')).toBeNull();
        await vi.advanceTimersByTimeAsync(300);
        f.detectChanges();
        expect(el.querySelector('.files .pad')!.textContent).toContain('Loading…');
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it('Esc closes an open new-branch popover first, not the screen', async () => {
    const { f, el, svc } = await setup();
    const closed = vi.fn();
    f.componentInstance.closed.subscribe(closed);
    svc.newBranch.set({ from: null, x: 10, y: 10 });
    el.querySelector('.log')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(svc.newBranch()).toBeNull();
    expect(closed).not.toHaveBeenCalled();
  });

  it('Esc closes the screen', async () => {
    const { f, el } = await setup();
    const closed = vi.fn();
    f.componentInstance.closed.subscribe(closed);
    el.querySelector('.log')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it('says so when the folder is not a repo', async () => {
    const { el } = await setup({ graph: null });
    expect(el.textContent).toContain('not a git repository');
  });

  it('arrow keys move the selection', async () => {
    const { f, el } = await setup();
    el.querySelector('.log')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown' }));
    await flush(f);
    expect(el.querySelector('.crow.sel .subj')!.textContent).toBe('Refresh cached log');
  });

  describe('right-click menus', () => {
    const items = (el: HTMLElement) => [...el.querySelectorAll('.bmenu .mi')].map((b) => b.textContent!.trim());
    const menuItem = (el: HTMLElement, label: string) => [...el.querySelectorAll<HTMLButtonElement>('.bmenu button')].find((b) => b.textContent!.trim() === label);

    it('the HEAD commit row offers Undo commit, which undoes and shows the uncommitted row', async () => {
      const { f, el, api, svc } = await setup();
      api.gitLastCommit.mockResolvedValue({ hash: H(2), short: H(2).slice(-7), subject: 's', message: 'T-39: m', timeSecs: 1, pushed: false, merge: false, undoable: true } as never);
      const headRow = () => [...el.querySelectorAll<HTMLElement>('.crow')].find((r) => r.textContent!.includes('T-39: notification'))!;
      headRow().click();
      await flush(f);
      headRow().dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5, button: 2 }));
      await flush(f);
      expect(items(el)).toEqual(['Create branch here…', 'Copy SHA', 'Undo commit']);
      menuItem(el, 'Undo commit')!.click();
      await flush(f);
      expect(api.gitUndoCommit).toHaveBeenCalledWith('w1', H(2));
      expect(svc.undone()?.hash).toBe(H(2));
      expect(svc.note()).toMatchObject({ kind: 'ok', action: { label: 'Redo' } });
      expect(el.querySelector('.crow.sel')!.classList).toContain('working');
      expect(el.querySelector('aside.detail hmx-git-changes')).toBeTruthy();
    });

    it('commit menu offers Create branch here and Copy SHA on any commit', async () => {
      const { f, el, svc } = await setup();
      const clip = vi.spyOn(PaneClipboard.prototype, 'writeText').mockResolvedValue();
      const row0 = el.querySelectorAll<HTMLElement>('.crow:not(.working)')[0];
      row0.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
      await flush(f);
      expect(items(el)).toEqual(['Create branch here…', 'Copy SHA']);
      menuItem(el, 'Copy SHA')!.click();
      await flush(f);
      expect(clip).toHaveBeenCalledWith(H(1));
      expect(svc.note()).toMatchObject({ kind: 'ok', text: `Copied ${H(1).slice(-7)}.` });
      row0.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
      await flush(f);
      menuItem(el, 'Create branch here…')!.click();
      expect(svc.newBranch()).toMatchObject({ from: H(1) });
    });

    it('the HEAD commit adds Undo commit when undoable; the uncommitted row has no menu', async () => {
      const { f, el, api } = await setup();
      api.gitLastCommit.mockResolvedValue({ hash: H(2), short: 's', subject: 's', message: 'm', timeSecs: 1, pushed: false, merge: false, undoable: true } as never);
      const headRow = [...el.querySelectorAll<HTMLElement>('.crow')].find((r) => r.textContent!.includes('T-39: notification'))!;
      headRow.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
      await flush(f);
      expect(items(el)).toEqual(['Create branch here…', 'Copy SHA', 'Undo commit']);
      el.querySelector<HTMLElement>('.crow.working')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
      await flush(f);
      expect(el.querySelector('.bmenu')).toBeNull();
    });
  });
});

describe('GitViewComponent in a narrow window', () => {
  let resize: (width: number) => void;

  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: (entries: { contentRect: { width: number } }[]) => void) {
        resize = (width) => cb([{ contentRect: { width } }]);
      }
      observe() {}
      disconnect() {}
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  async function narrow() {
    const s = await setup({ dirty: true });
    resize(460);
    await flush(s.f);
    const tab = (name: string) => [...s.el.querySelectorAll<HTMLButtonElement>('.panes button')].find((b) => b.textContent!.trim() === name)!;
    const shown = () => s.el.querySelector('.panes button[aria-pressed="true"]')!.textContent!.trim();
    const click = async (target: HTMLElement) => { target.click(); await flush(s.f); };
    return { ...s, tab, shown, click };
  }

  it('has no switcher when wide', async () => {
    const { f, el } = await setup();
    resize(1000);
    await flush(f);
    expect(el.classList.contains('narrow')).toBe(false);
    expect(el.querySelector('.panes')).toBeNull();
  });

  it('shows one column at a time, History first', async () => {
    const { el, tab, shown, click } = await narrow();
    expect(el.classList.contains('narrow')).toBe(true);
    expect(el.getAttribute('data-pane')).toBe('history');
    expect(shown()).toBe('History');
    await click(tab('Branches'));
    expect(el.getAttribute('data-pane')).toBe('branches');
    await click(tab('Changes'));
    expect(el.getAttribute('data-pane')).toBe('changes');
  });

  it('a click on a commit goes to Changes; arrow keys stay in History; Enter goes', async () => {
    const { f, el, tab, shown, click } = await narrow();
    await click(el.querySelector<HTMLElement>(`.crow[data-hash="${H(2)}"]`)!);
    expect(shown()).toBe('Changes');
    await click(tab('History'));
    const log = el.querySelector('.log')!;
    log.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await flush(f);
    expect(shown()).toBe('History');
    log.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flush(f);
    expect(shown()).toBe('Changes');
  });

  it('picking a branch in Branches shows it in History', async () => {
    const { el, tab, shown, click } = await narrow();
    await click(tab('Branches'));
    await click(el.querySelector<HTMLElement>('hmx-git-sidebar .br')!);
    expect(shown()).toBe('History');
  });

  it('an open file diff goes back to Changes', async () => {
    const { el, tab, shown, click } = await narrow();
    await click(tab('Changes'));
    await click(el.querySelector<HTMLElement>('.detail [data-path="a"]')!);
    const back = el.querySelector<HTMLButtonElement>('hmx-git-diff button')!;
    expect(back.textContent!.trim()).toBe('Changes');
    await click(back);
    expect(shown()).toBe('Changes');
  });

  it('a workspace switch starts at History again', async () => {
    const { f, tab, shown, click } = await narrow();
    await click(tab('Branches'));
    f.componentRef.setInput('workspaceId', 'w2');
    await flush(f);
    expect(shown()).toBe('History');
  });
});
