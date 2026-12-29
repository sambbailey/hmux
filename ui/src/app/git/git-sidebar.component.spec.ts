import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BranchDto, GraphCommitDto, GraphDto, HmuxApi, StashDto, TicketDto } from '../api.service';
import { GitSidebarComponent } from './git-sidebar.component';
import { GitViewComponent } from './git-view.component';
import { GitViewService } from './git-view.service';

const H = (n: number) => n.toString(16).padStart(40, '0');
const commit = (n: number, parents: number[], subject: string, extra: Partial<GraphCommitDto> = {}): GraphCommitDto => ({
  hash: H(n), short: H(n).slice(-7), parents: parents.map(H), subject, author: 'Sam Bailey', timeSecs: 1, refs: [], tags: [], head: false, ...extra,
});

const withFeature = (): GraphDto => ({
  ...GRAPH,
  branches: [...GRAPH.branches, { name: 'feature/x', hash: H(1), remote: false, current: false, upstream: null, ahead: 2, behind: 0, timeSecs: 1 }],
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

const STASHES: StashDto[] = [
  { name: 'stash@{0}', hash: H(70), message: 'WIP on login form', branch: 'master', timeSecs: Math.floor(Date.now() / 1000) - 7200 },
  { name: 'stash@{1}', hash: H(71), message: 'spike: retry loop', branch: 'feature/x', timeSecs: Math.floor(Date.now() / 1000) - 86400 * 3 },
];

async function setup(opts: { dirty?: boolean; graph?: GraphDto | null; stashes?: StashDto[]; tickets?: TicketDto[] } = {}) {
  const api = {
    gitStashList: vi.fn(async (_w: string) => opts.stashes ?? []),
    gitStashApply: vi.fn(async (_w: string, _h: string, _pop: boolean) => ({ conflicts: [] as string[] })),
    gitStashDrop: vi.fn(async (_w: string, _h: string) => undefined),
    gitGraph: vi.fn(async () => (opts.graph === undefined ? GRAPH : opts.graph)),
    gitStatus: vi.fn(async () => ({ branch: 'master', detached: false, upstream: 'origin/master', base: 'origin/master', ahead: 0, behind: 0, files: opts.dirty ? [{ path: 'a', dir: '', name: 'a', status: 'modified', added: 1, removed: 0, tracked: true, origPath: null }] : [] })),
    gitLog: vi.fn(async () => ({ commits: [], total: 0 })),
    gitCommitFiles: vi.fn(async () => [{ path: 'src/a.ts', status: 'M', old: 'x\n', new: 'y\n' }]),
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

describe('GitSidebarComponent (through the view)', () => {
  const many = (): GraphDto => ({
    ...GRAPH,
    branches: [
      ...GRAPH.branches,
      { name: 'feature/x', hash: H(1), remote: false, current: false, upstream: null, ahead: 2, behind: 0, timeSecs: 3 },
      { name: 'done/a', hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 2 },
      { name: 'done/b', hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 },
    ],
  });
  const expand = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('.shb')].find((b) => b.textContent!.includes('Remote'))!.click();
  const row = (el: HTMLElement, name: string) => [...el.querySelectorAll('.brw')].find((r) => r.querySelector('.bn')!.textContent === name) as HTMLElement;
  const tick = (el: HTMLElement, name: string, mods: { shiftKey?: boolean; ctrlKey?: boolean; metaKey?: boolean } = {}) => row(el, name).querySelector('.br')!.dispatchEvent(new MouseEvent('click', { bubbles: true, ...mods }));
  const rclick = (el: HTMLElement, name: string) => row(el, name).querySelector('.br')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10, button: 2 }));
  const menuItem = (el: HTMLElement, label: string) => [...el.querySelectorAll<HTMLButtonElement>('.bmenu button')].find((b) => b.textContent!.trim() === label);
  /** Delete one branch from its right-click menu. */
  const del = async (f: Parameters<typeof flush>[0], el: HTMLElement, name: string) => {
    rclick(el, name);
    f.detectChanges();
    menuItem(el, 'Delete')!.click();
    f.detectChanges();
  };

  it('current and default branches cannot be selected or deleted', async () => {
    const { f, el } = await setup({ graph: withFeature() });
    tick(el, 'master', { ctrlKey: true });
    rclick(el, 'master');
    f.detectChanges();
    expect(el.querySelector('.br.picked')).toBeNull();
    expect(menuItem(el, 'Delete')).toBeUndefined();
  });

  describe('right-click menus', () => {
    const items = (el: HTMLElement) => [...el.querySelectorAll('.bmenu .mi')].map((b) => b.textContent!.trim());

    it('a local branch offers Switch to, Merge into current, Rename and Delete', async () => {
      const { f, el } = await setup({ graph: many() });
      rclick(el, 'feature/x');
      f.detectChanges();
      expect(el.querySelector('.bmenu')!.classList).toContain('hmx-pop');
      expect(items(el)).toEqual(['Switch to', 'New branch from here…', 'Merge into master…', 'Rename', 'Delete']);
    });

    it('Switch to switches the checkout', async () => {
      const { f, el, api, svc } = await setup({ graph: many() });
      rclick(el, 'feature/x');
      f.detectChanges();
      menuItem(el, 'Switch to')!.click();
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feature/x', false);
      expect(el.querySelector('.bmenu')).toBeNull();
      expect(svc.busy()).toBeNull();
    });

    it('the current branch offers New branch from here… and Rename; New branch opens the popover from it', async () => {
      const { f, el, svc } = await setup({ graph: many() });
      rclick(el, 'master');
      f.detectChanges();
      expect(items(el)).toEqual(['New branch from here…']);
      menuItem(el, 'New branch from here…')!.click();
      expect(svc.newBranch()).toMatchObject({ from: 'master' });
      await flush(f);
      expect(el.querySelector('hmx-git-new-branch .hmx-pop')).toBeTruthy();
      expect(el.querySelector('.bnew-in')).toBeNull();
    });

    it('a ticket branch offers New branch from here… too', async () => {
      const { f, el, svc } = await setup({ graph: many() });
      rclick(el, 'T-35');
      f.detectChanges();
      menuItem(el, 'New branch from here…')!.click();
      expect(svc.newBranch()).toMatchObject({ from: 'hmux/t-35-prefetch' });
    });

    it('a remote branch starts the new branch at the remote ref', async () => {
      const { f, el, svc } = await setup({ graph: { ...GRAPH, branches: [...GRAPH.branches, { name: 'origin/feat/x', hash: H(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }] } });
      expand(el);
      f.detectChanges();
      rclick(el, 'origin/feat/x');
      f.detectChanges();
      expect(items(el)).toEqual(['New branch from here…', 'Delete from remote']);
      menuItem(el, 'New branch from here…')!.click();
      expect(svc.newBranch()).toMatchObject({ from: 'origin/feat/x' });
    });

    it('opening one menu closes the other', async () => {
      const { f, el } = await setup({ graph: many() });
      const commitRow = () => [...el.querySelectorAll<HTMLElement>('.crow:not(.working)')].find((r) => r.textContent!.includes('Initial commit'))!;
      rclick(el, 'feature/x');
      f.detectChanges();
      expect(el.querySelectorAll('.bmenu').length).toBe(1);
      commitRow().dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5, button: 2 }));
      await flush(f);
      expect(items(el)).toEqual(['Create branch here…', 'Copy SHA']);
      rclick(el, 'feature/x');
      f.detectChanges();
      expect(items(el)).toEqual(['Switch to', 'New branch from here…', 'Merge into master…', 'Rename', 'Delete']);
    });

    it('an origin branch offers New branch and Delete from remote', async () => {
      const { f, el } = await setup({ graph: { ...GRAPH, branches: [...GRAPH.branches, { name: 'origin/feat/x', hash: H(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }] } });
      expand(el);
      f.detectChanges();
      rclick(el, 'origin/feat/x');
      f.detectChanges();
      expect(items(el)).toEqual(['New branch from here…', 'Delete from remote']);
      rclick(el, 'origin/master');
      f.detectChanges();
      expect(items(el)).toEqual(['New branch from here…']);
    });


    it('Esc closes the menu, not the screen', async () => {
      const { f, el } = await setup({ graph: many() });
      const closed = vi.fn();
      f.componentInstance.closed.subscribe(closed);
      rclick(el, 'feature/x');
      f.detectChanges();
      row(el, 'feature/x').querySelector('.br')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      f.detectChanges();
      expect(el.querySelector('.bmenu')).toBeNull();
      expect(closed).not.toHaveBeenCalled();
    });

  });

  it('cmd-click selection includes the open branch, top-to-bottom and bottom-to-top', async () => {
    const { f, el } = await setup({ graph: many() });
    const picked = () => [...el.querySelectorAll('.br.picked .bn')].map((n) => n.textContent);
    tick(el, 'feature/x');
    f.detectChanges(); // the open branch reaches the sidebar as an input
    tick(el, 'done/b', { metaKey: true });
    f.detectChanges();
    expect(picked()).toEqual(['feature/x', 'done/b']);
    tick(el, 'done/a');
    f.detectChanges();
    tick(el, 'feature/x', { metaKey: true });
    f.detectChanges();
    expect(picked()).toEqual(['feature/x', 'done/a']);
  });

  it('a single unmerged branch asks in a modal, lists the commit count, and Undo restores it', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    await del(f, el, 'feature/x');
    const dlg = el.querySelector('hmx-confirm-dialog')!;
    expect(dlg.classList).toContain('hmx-modal-backdrop');
    expect(dlg.textContent).toContain('feature/x');
    expect(dlg.textContent).toContain('2 commits not on master');
    expect(dlg.textContent).toContain('this branch');
    expect(dlg.textContent).not.toContain('these branches');
    expect(api.gitDeleteBranches).not.toHaveBeenCalled();
    ([...dlg.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['feature/x']);
    expect(el.querySelector('hmx-git-strip')!.textContent).toContain('Deleted feature/x.');
    (el.querySelector('hmx-git-strip .act') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitRestoreBranch).toHaveBeenCalledWith('w1', 'feature/x', H(9));
    expect(el.querySelector('hmx-git-strip .msg')).toBeNull();
  });

  it('Cancel closes the modal without deleting', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    await del(f, el, 'feature/x');
    ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Cancel'))!.click();
    f.detectChanges();
    expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    expect(api.gitDeleteBranches).not.toHaveBeenCalled();
  });

  it('a single fully merged branch deletes immediately, no modal', async () => {
    const { f, el, api } = await setup({ graph: many() });
    await del(f, el, 'done/a');
    await flush(f);
    expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['done/a']);
  });

  it('ctrl-click multi-selects, right-click Delete N confirms a batch; one Undo restores all', async () => {
    const { f, el, api } = await setup({ graph: many() });
    tick(el, 'feature/x', { ctrlKey: true });
    tick(el, 'done/b', { ctrlKey: true });
    f.detectChanges();
    expect(row(el, 'feature/x').querySelector('.br')!.classList).toContain('picked');
    expect(row(el, 'done/a').querySelector('.br')!.classList).not.toContain('picked');
    rclick(el, 'done/b');
    f.detectChanges();
    expect(el.querySelector('.bmenu')!.textContent).toContain('Delete 2 branches');
    menuItem(el, 'Delete 2 branches')!.click();
    f.detectChanges();
    const dlg = el.querySelector('hmx-confirm-dialog')!;
    expect(dlg.textContent).toContain('Delete 2 branches?');
    ([...dlg.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['feature/x', 'done/b']);
    expect(el.querySelector('hmx-git-strip')!.textContent).toContain('Deleted 2 branches.');
    (el.querySelector('hmx-git-strip .act') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitRestoreBranch).toHaveBeenCalledTimes(2);
  });

  it('a batch delete that partly fails keeps the error and an Undo for the deleted ones', async () => {
    const { f, el, api } = await setup({ graph: many() });
    api.gitDeleteBranches.mockImplementation(async (_w: string, names: string[]) =>
      names.map((name, i) => (i === 2 ? { name, hash: null, error: 'not fully merged' } : { name, hash: H(9), error: null })),
    );
    tick(el, 'feature/x', { ctrlKey: true });
    tick(el, 'done/a', { ctrlKey: true });
    tick(el, 'done/b', { ctrlKey: true });
    f.detectChanges();
    rclick(el, 'done/b');
    f.detectChanges();
    menuItem(el, 'Delete 3 branches')!.click();
    f.detectChanges();
    ([...el.querySelector('hmx-confirm-dialog')!.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    await flush(f);
    const strip = el.querySelector('hmx-git-strip')!;
    expect(strip.textContent).toContain('not fully merged');
    expect(strip.querySelector('.err')).not.toBeNull();
    (strip.querySelector('.act') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitRestoreBranch).toHaveBeenCalledTimes(2);
  });

  it('mac Ctrl+click (contextmenu, button 0) toggles the selection and opens no menu', async () => {
    const { f, el } = await setup({ graph: many() });
    const ctrlClick = (n: string, shiftKey = false) =>
      row(el, n).querySelector('.br')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, ctrlKey: true, shiftKey, button: 0 }));
    ctrlClick('feature/x');
    ctrlClick('done/a');
    f.detectChanges();
    expect(el.querySelectorAll('.br.picked').length).toBe(2);
    expect(el.querySelector('.bmenu')).toBeNull();
    ctrlClick('done/a');
    f.detectChanges();
    expect(el.querySelectorAll('.br.picked').length).toBe(1);
    ctrlClick('done/b', true);
    f.detectChanges();
    expect(el.querySelectorAll('.br.picked').length).toBe(3);
    expect(el.querySelector('.bmenu')).toBeNull();
  });

  it('cancelling the confirm keeps the selection', async () => {
    const { f, el } = await setup({ graph: many() });
    tick(el, 'feature/x', { ctrlKey: true });
    tick(el, 'done/a', { ctrlKey: true });
    rclick(el, 'done/a');
    f.detectChanges();
    menuItem(el, 'Delete 2 branches')!.click();
    f.detectChanges();
    ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Cancel'))!.click();
    f.detectChanges();
    expect(el.querySelectorAll('.br.picked').length).toBe(2);
  });

  it('shift-click selects a range', async () => {
    const { f, el } = await setup({ graph: many() });
    tick(el, 'feature/x', { ctrlKey: true });
    tick(el, 'done/b', { shiftKey: true });
    f.detectChanges();
    expect(el.querySelectorAll('.br.picked').length).toBe(3);
  });

  it('right-click on an unselected row targets just that row; plain click clears the selection', async () => {
    const { f, el } = await setup({ graph: many() });
    tick(el, 'feature/x', { ctrlKey: true });
    rclick(el, 'done/a');
    f.detectChanges();
    expect(menuItem(el, 'Delete')).toBeTruthy();
    expect(el.querySelectorAll('.br.picked').length).toBe(1);
    tick(el, 'done/b');
    f.detectChanges();
    expect(el.querySelector('.br.picked')).toBeNull();
    expect(el.querySelector('.bmenu')).toBeNull();
  });

  it('a branch that fails to delete is reported and the rest are still undoable', async () => {
    const { f, el, api } = await setup({ graph: many() });
    api.gitDeleteBranches.mockResolvedValueOnce([
      { name: 'done/a', hash: H(5), error: null },
      { name: 'done/b', hash: null, error: "'done/b' is checked out in another worktree" },
    ]);
    tick(el, 'done/a', { ctrlKey: true });
    tick(el, 'done/b', { ctrlKey: true });
    rclick(el, 'done/b');
    f.detectChanges();
    menuItem(el, 'Delete 2 branches')!.click();
    f.detectChanges();
    ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Delete'))!.click();
    await flush(f);
    expect(el.textContent).toContain("done/b: 'done/b' is checked out in another worktree");
    expect(el.querySelector('hmx-git-strip [role="alert"]')).not.toBeNull();
  });

  it('merged branches are dimmed with a tooltip, and there is no merge pill', async () => {
    const { el } = await setup({ graph: many() });
    expect(el.querySelector('.mbadge')).toBeNull();
    expect(row(el, 'master').querySelector('.br')!.classList).not.toContain('merged');
    expect(row(el, 'feature/x').querySelector('.br')!.classList).not.toContain('merged');
    expect(row(el, 'feature/x').querySelector('.bc')!.textContent).toBe('↑2');
    const done = row(el, 'done/a').querySelector('.br') as HTMLElement;
    expect(done.classList).toContain('merged');
    expect(done.title).toBe('done/a · merged into master');
    const t = [...el.querySelectorAll('.br')].find((b) => b.textContent!.includes('T-35'))!;
    expect(t.textContent).toContain('In progress');
    expect(t.classList).not.toContain('merged');
  });

  describe('sections', () => {
    const heads = (el: HTMLElement) => [...el.querySelectorAll('.sh')].map((h) => [h.querySelector('.shn')!.textContent, h.querySelector('.shc')!.textContent]);
    const names = (el: HTMLElement) => [...el.querySelectorAll('.branches .bn')].map((n) => n.textContent);

    it('show counts and Local has a +', async () => {
      const { el } = await setup({ graph: many() });
      expect(heads(el)).toEqual([['Local', '5'], ['Remote', '1'], ['Tags', '1']]);
      expect(el.querySelectorAll('.sh .plus').length).toBe(1);
      expect(el.querySelector('.sh .plus')!.closest('.sh')!.querySelector('.shn')!.textContent).toBe('Local');
    });

    it('the filter is always there', async () => {
      const { el } = await setup();
      expect(el.querySelector('.bfin')).toBeTruthy();
    });

    it('+ opens the new-branch popover from HEAD', async () => {
      const { f, el, svc } = await setup();
      (el.querySelector('.sh .plus') as HTMLElement).click();
      expect(svc.newBranch()).toMatchObject({ from: null });
      await flush(f);
      expect(el.querySelector('hmx-git-new-branch .hmx-pop')).toBeTruthy();
    });

    it('Remote starts collapsed and hides origin/HEAD', async () => {
      const g: GraphDto = { ...GRAPH, branches: [...GRAPH.branches, { name: 'origin/HEAD', hash: H(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }] };
      const { f, el } = await setup({ graph: g });
      expect(heads(el)[1]).toEqual(['Remote', '1']);
      expect(names(el)).not.toContain('origin/master');
      expect(el.querySelector('.shb[aria-expanded="false"]')!.textContent).toContain('Remote');
      expand(el);
      f.detectChanges();
      expect(names(el)).toContain('origin/master');
      expect(names(el)).not.toContain('origin/HEAD');
    });

    it('collapsing keeps the state for the session, in the service', async () => {
      const { f, el, svc } = await setup();
      const local = () => [...el.querySelectorAll<HTMLElement>('.shb')].find((b) => b.textContent!.includes('Local'))!;
      local().click();
      f.detectChanges();
      expect(names(el)).toEqual(['v1']);
      expect(svc.collapsed().local).toBe(true);
      local().click();
      f.detectChanges();
      expect(names(el)).toEqual(['master', 'T-35', 'v1']);
    });

    it('a filter match shows inside a collapsed Remote', async () => {
      const { f, el } = await setup({ graph: many() });
      const input = el.querySelector('.bfin') as HTMLInputElement;
      input.value = 'origin';
      input.dispatchEvent(new Event('input'));
      await flush(f);
      expect(names(el)).toEqual(['origin/master']);
    });

    it('tags list read-only with a short SHA, and clicking one selects its commit', async () => {
      const { f, el } = await setup();
      const t = [...el.querySelectorAll('.tg')].find((r) => r.textContent!.includes('v1')) as HTMLElement;
      expect(t.querySelector('.mono')!.textContent).toBe(H(3).slice(0, 7));
      t.click();
      await flush(f);
      expect(el.querySelector('.crow.sel .subj')!.textContent).toBe('Initial commit');
    });
  });

  describe('sidebar filter', () => {
    const local = (name: string, timeSecs = 1): BranchDto => ({ name, hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs });
    /** GRAPH's 3 branches plus `extra` more locals (feature/x, done/a, done/b, then pad/N). */
    const sized = (extra: number): GraphDto => ({
      ...GRAPH,
      branches: [...GRAPH.branches, ...['feature/x', 'done/a', 'done/b'].slice(0, extra).map((n, i) => local(n, 9 - i)), ...Array.from({ length: Math.max(0, extra - 3) }, (_, i) => local(`pad/${i}`, 0))],
    });
    const type = async (f: Parameters<typeof flush>[0], el: HTMLElement, v: string) => {
      const input = el.querySelector('.bfin') as HTMLInputElement;
      input.value = v;
      input.dispatchEvent(new Event('input'));
      await flush(f);
    };
    const names = (el: HTMLElement) => [...el.querySelectorAll('.branches .bn')].map((n) => n.textContent);

    it('narrows Local, Remote and Tags by substring and shows a count', async () => {
      const { f, el } = await setup({ graph: sized(10) });
      await type(f, el, 'DONE');
      expect(names(el)).toEqual(['done/a', 'done/b']);
      expect(el.querySelector('.bfc')!.textContent).toBe('2 matches');
      await type(f, el, 'origin');
      expect(names(el)).toEqual(['origin/master']);
      expect(el.querySelector('.bfc')!.textContent).toBe('1 match');
      expect([...el.querySelectorAll('.sh .shn')].map((h) => h.textContent)).toEqual(['Remote']);
    });

    it('matches a ticket branch by T-n and by title', async () => {
      const { f, el } = await setup({ graph: sized(10) });
      await type(f, el, 't-35');
      expect(names(el)).toEqual(['T-35']);
      await type(f, el, 'prefetch git');
      expect(names(el)).toEqual(['T-35']);
      await type(f, el, 'nothing-like-this');
      expect(names(el)).toEqual([]);
      expect(el.querySelector('.bnone')!.textContent).toContain('No matches');
    });

    it('Esc clears the filter without closing the view', async () => {
      const { f, el } = await setup({ graph: sized(10) });
      const closed = vi.fn();
      f.componentInstance.closed.subscribe(closed);
      await type(f, el, 'master');
      expect(names(el)).not.toContain('T-35');
      const input = el.querySelector('.bfin') as HTMLInputElement;
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      await flush(f);
      expect(input.value).toBe('');
      expect(names(el)).toContain('T-35');
      expect(el.querySelector('.bfc')).toBeNull();
      expect(closed).not.toHaveBeenCalled();
    });
  });

  describe('deleting remote and ticket branches', () => {
    const withRemote = (): GraphDto => ({
      ...GRAPH,
      branches: [...GRAPH.branches, { name: 'origin/feat/x', hash: H(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }, { name: 'origin/HEAD', hash: H(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }],
    });
    const confirm = (el: HTMLElement, label: string) => ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === label))!;

    const askRemote = (f: { detectChanges(): void; nativeElement: HTMLElement }, name: string) => {
      const el = f.nativeElement;
      expand(el);
      f.detectChanges();
      rclick(el, name);
      f.detectChanges();
      menuItem(el, 'Delete from remote')!.click();
      f.detectChanges();
    };

    it('never offers to delete the default branch, and never lists the remote HEAD', async () => {
      const { f, el } = await setup({ graph: withRemote() });
      expand(el);
      f.detectChanges();
      expect([...el.querySelectorAll('.bn')].map((n) => n.textContent)).not.toContain('origin/HEAD');
      rclick(el, 'origin/master');
      f.detectChanges();
      expect(menuItem(el, 'Delete from remote')).toBeUndefined();
      expect(menuItem(el, 'New branch from here…')).toBeTruthy();
      rclick(el, 'origin/feat/x');
      f.detectChanges();
      expect(menuItem(el, 'Delete from remote')).toBeTruthy();
    });

    it('a remote branch is deleted only after the modal confirms', async () => {
      const { f, el, api } = await setup({ graph: withRemote() });
      askRemote(f, 'origin/feat/x');
      expect(el.querySelector('hmx-confirm-dialog')!.textContent).toContain('Delete origin/feat/x from the remote?');
      expect(api.gitDeleteRemoteBranch).not.toHaveBeenCalled();
      confirm(el, 'Delete from remote').click();
      await flush(f);
      expect(api.gitDeleteRemoteBranch).toHaveBeenCalledWith('w1', 'origin/feat/x');
      expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    });

    it('shows git\'s error when the remote refuses', async () => {
      const { f, el, api } = await setup({ graph: withRemote() });
      api.gitDeleteRemoteBranch.mockRejectedValueOnce(new Error('remote: Permission denied'));
      askRemote(f, 'origin/feat/x');
      confirm(el, 'Delete from remote').click();
      await flush(f);
      expect(el.querySelector('hmx-git-strip [role="alert"]')!.textContent).toContain('Permission denied');
    });

    it('names a sub-task T-<epic>.<n> in its row and delete warning', async () => {
      const { f, el } = await setup({ tickets: [{ ...ticket(35, 'hmux/t-35-prefetch', 'Prefetch'), parentId: 30, subtaskIndex: 1 }] });
      await del(f, el, 'T-30.1');
      expect(el.querySelector('hmx-confirm-dialog')!.textContent).toContain('T-30.1 is still in progress');
    });

    it('a ticket branch always asks, and warns when the ticket is still active', async () => {
      const { f, el, api } = await setup();
      await del(f, el, 'T-35');
      const dlg = el.querySelector('hmx-confirm-dialog')!;
      expect(dlg.textContent).toContain('hmux/t-35-prefetch');
      expect(dlg.textContent).toContain('T-35 is still in progress');
      expect(api.gitDeleteBranches).not.toHaveBeenCalled();
      confirm(el, 'Delete').click();
      await flush(f);
      expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['hmux/t-35-prefetch']);
    });
  });

  describe('rename', () => {
    const start = async (f: Parameters<typeof flush>[0], el: HTMLElement, name: string) => {
      rclick(el, name);
      f.detectChanges();
      menuItem(el, 'Rename')!.click();
      await flush(f);
      return el.querySelector('.bren-in') as HTMLInputElement;
    };

    it('the default branch has no Rename', async () => {
      const { f, el } = await setup({ graph: { ...many(), branches: many().branches.map((b) => (b.name === 'master' ? { ...b, current: false } : b.name === 'feature/x' ? { ...b, current: true } : b)) } });
      rclick(el, 'master');
      f.detectChanges();
      expect(menuItem(el, 'Rename')).toBeUndefined();
      expect(menuItem(el, 'Switch to')).toBeTruthy();
    });

    it('Enter renames and reloads; Esc cancels', async () => {
      const { f, el, api } = await setup({ graph: many() });
      let input = await start(f, el, 'feature/x');
      expect(input.value).toBe('feature/x');
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      await flush(f);
      expect(el.querySelector('.bren-in')).toBeNull();
      expect(api.gitRenameBranch).not.toHaveBeenCalled();
      input = await start(f, el, 'feature/x');
      input.value = 'feature/y';
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      await flush(f);
      expect(api.gitRenameBranch).toHaveBeenCalledWith('w1', 'feature/x', 'feature/y');
      expect(api.gitGraph.mock.calls.length).toBeGreaterThan(1);
    });

    it('shows git\'s reason when the rename is rejected', async () => {
      const { f, el, api } = await setup({ graph: many() });
      api.gitRenameBranch.mockRejectedValueOnce(new Error("A branch named 'done/a' already exists."));
      const input = await start(f, el, 'feature/x');
      input.value = 'done/a';
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      await flush(f);
      expect(el.querySelector('hmx-git-strip [role="alert"]')!.textContent).toContain("already exists");
    });
  });

  describe('merge', () => {
    const ask = async (f: Parameters<typeof flush>[0] & { nativeElement: HTMLElement }, name: string) => {
      const el = f.nativeElement;
      expand(el);
      f.detectChanges();
      rclick(el, name);
      f.detectChanges();
      menuItem(el, 'Merge into master…')!.click();
      await flush(f);
    };

    it('the checked-out branch offers no merge', async () => {
      const { f, el } = await setup({ graph: many() });
      rclick(el, 'master');
      f.detectChanges();
      expect([...el.querySelectorAll('.bmenu .mi')].some((b) => b.textContent!.includes('Merge'))).toBe(false);
    });
    const confirm = (el: HTMLElement) => [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === 'Merge')!;

    it('the modal shows source, target and commit count before merging', async () => {
      const { f, el, api } = await setup({ graph: many() });
      await ask(f, 'feature/x');
      const dlg = el.querySelector('hmx-confirm-dialog')!;
      expect(api.gitMergePreview).toHaveBeenCalledWith('w1', 'feature/x');
      expect(dlg.textContent).toContain('Merge feature/x into master?');
      expect(dlg.textContent).toContain('feature/x → master');
      expect(dlg.textContent).toContain('2 commits');
      expect(api.gitMergeBranch).not.toHaveBeenCalled();
      confirm(el).click();
      await flush(f);
      expect(api.gitMergeBranch).toHaveBeenCalledWith('w1', 'feature/x');
      expect(el.querySelector('.bmerge')).toBeNull();
    });

    it('a conflict lists the files and offers Abort', async () => {
      const { f, el, api } = await setup({ graph: many() });
      await ask(f, 'feature/x');
      api.gitMergeBranch.mockResolvedValueOnce({ conflicts: ['a.txt', 'src/b.ts'] });
      api.gitMergeStatus.mockResolvedValue(['a.txt', 'src/b.ts']);
      confirm(el).click();
      await flush(f);
      const box = el.querySelector('.bmerge')!;
      expect(box.textContent).toContain('a.txt');
      expect(box.textContent).toContain('src/b.ts');
      api.gitMergeStatus.mockResolvedValue(null);
      (box.querySelector('.bbtn.danger') as HTMLButtonElement).click();
      await flush(f);
      expect(api.gitMergeAbort).toHaveBeenCalledWith('w1');
      expect(el.querySelector('.bmerge')).toBeNull();
    });

    it('a merge left in progress shows its conflicts after a reload', async () => {
      const { f, el, api } = await setup({ graph: many() });
      expect(el.querySelector('.bmerge')).toBeNull();
      api.gitMergeStatus.mockResolvedValue(['a.txt']);
      await f.componentInstance.reload();
      await flush(f);
      expect(el.querySelector('.bmerge')!.textContent).toContain('a.txt');
    });

    it("git's refusal on a dirty tree is shown", async () => {
      const { f, el, api } = await setup({ graph: many() });
      await ask(f, 'feature/x');
      api.gitMergeBranch.mockRejectedValueOnce(new Error('error: Your local changes to the following files would be overwritten by merge:\n\ta.txt'));
      confirm(el).click();
      await flush(f);
      expect(el.querySelector('hmx-git-strip [role="alert"]')!.textContent).toContain('would be overwritten by merge');
      expect(el.querySelector('.bmerge')).toBeNull();
    });
  });

  describe('on its own', () => {
    const mount = (extra: Record<string, unknown> = {}) => {
      const api = { gitSwitchBranch: vi.fn(async (..._a: unknown[]) => undefined) };
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
      const f = TestBed.createComponent(GitSidebarComponent);
      const inputs = { workspaceId: 'w1', graph: GRAPH, status: null, tickets: [ticket(35, 'hmux/t-35-prefetch', 'Prefetch git log')], selectedBranch: null, colors: new Map([['master', 'rgb(1, 2, 3)']]), ...extra };
      for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
      f.detectChanges();
      return { f, el: f.nativeElement as HTMLElement, api, svc: TestBed.inject(GitViewService) };
    };

    it('lists Local (ticket branches by ticket), Remote and Tags from its inputs, dotted in the given colors', () => {
      const { el } = mount();
      expect([...el.querySelectorAll('.sh .shn')].map((n) => n.textContent)).toEqual(['Local', 'Remote', 'Tags']);
      expect([...el.querySelectorAll('.bn')].map((n) => n.textContent)).toEqual(['master', 'T-35', 'v1']);
      expect(el.querySelector('.br .bg')!.getAttribute('stroke')).toBe('rgb(1, 2, 3)');
    });

    it('a tag click emits pickTag', () => {
      const { f, el } = mount();
      const got = vi.fn();
      f.componentInstance.pickTag.subscribe(got);
      (el.querySelector('.tg') as HTMLElement).click();
      expect(got).toHaveBeenCalledWith({ name: 'v1', hash: H(3), timeSecs: 1 });
    });

    it('a click emits pickBranch', () => {
      const { f, el } = mount();
      const picked = vi.fn();
      f.componentInstance.pickBranch.subscribe(picked);
      (el.querySelector('.br') as HTMLElement).click();
      expect(picked).toHaveBeenCalledWith(expect.objectContaining({ name: 'master' }));
    });

    it('switching goes through the service, says so, and asks for a reload', async () => {
      const { f, el, api, svc } = mount({ graph: { ...GRAPH, branches: [...GRAPH.branches, { name: 'feature/x', hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }] } });
      const changed = vi.fn();
      f.componentInstance.changed.subscribe(changed);
      row(el, 'feature/x').querySelector('.br')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
      f.detectChanges();
      menuItem(el, 'Switch to')!.click();
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feature/x', false);
      expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Switched to feature/x.' });
      expect(changed).toHaveBeenCalled();
    });
  });

  describe('GitViewService.switchBranch', () => {
    it('says what happened, passes the start point, and fails with git\'s message', async () => {
      const api = { gitSwitchBranch: vi.fn(async (..._a: unknown[]) => undefined) };
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
      const svc = TestBed.inject(GitViewService);
      const t0 = svc.tick();
      expect(await svc.switchBranch('w1', 'n', true, 'abc')).toBe(true);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'n', true, 'abc');
      expect(svc.note()?.text).toBe('Created and switched to n.');
      expect(svc.tick()).toBe(t0 + 1);
      expect(svc.busy()).toBeNull();
      api.gitSwitchBranch.mockRejectedValueOnce(new Error('error: dirty'));
      expect(await svc.switchBranch('w1', 'm', false)).toBe(false);
      expect(svc.note()).toMatchObject({ kind: 'err', text: 'error: dirty' });
    });
  });

  describe('stashes', () => {
    const shead = (el: HTMLElement) => [...el.querySelectorAll('.sh')].find((h) => h.querySelector('.shn')!.textContent === 'Stashes') as HTMLElement | undefined;
    const srow = (el: HTMLElement, msg: string) => [...el.querySelectorAll<HTMLElement>('.br.st')].find((r) => r.querySelector('.bn')!.textContent === msg)!;
    const sctx = (el: HTMLElement, msg: string) => srow(el, msg).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10, button: 2 }));
    const detailBtn = (el: HTMLElement, label: string) => [...el.querySelectorAll<HTMLButtonElement>('aside.detail .sact button')].find((b) => b.textContent!.trim() === label)!;

    it('lists stashes with a count', async () => {
      const { el } = await setup({ stashes: STASHES });
      expect(shead(el)!.querySelector('.shc')!.textContent).toBe('2');
      expect(shead(el)!.querySelector('.plus')).toBeNull();
      const r = srow(el, 'WIP on login form');
      expect(r.querySelector('.sbr')!.textContent).toBe('master');
      expect(r.querySelector('.bc')!.textContent).toBe('2h');
      expect(srow(el, 'spike: retry loop').querySelector('.bc')!.textContent).toBe('3d');
    });

    it('has no section when there are no stashes; a failed list stays quiet', async () => {
      const { el, svc } = await setup();
      expect(shead(el)).toBeUndefined();
      TestBed.resetTestingModule();
      const r = await setup({ stashes: STASHES });
      r.api.gitStashList.mockRejectedValue(new Error('no stash'));
      r.svc.tick.update((n) => n + 1);
      await flush(r.f);
      expect(shead(r.el)!.querySelector('.shc')!.textContent).toBe('2');
      expect(r.svc.note()).toBeNull();
      expect(svc).toBeTruthy();
    });

    it('the filter matches message and branch', async () => {
      const { f, el } = await setup({ stashes: STASHES });
      const inp = el.querySelector<HTMLInputElement>('.bfin')!;
      inp.value = 'retry';
      inp.dispatchEvent(new Event('input'));
      f.detectChanges();
      expect([...el.querySelectorAll('.br.st .bn')].map((n) => n.textContent)).toEqual(['spike: retry loop']);
    });

    it('clicking a stash shows its files in the detail', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      srow(el, 'WIP on login form').click();
      await flush(f);
      expect(api.gitCommitFiles).toHaveBeenCalledWith('w1', H(70));
      expect(srow(el, 'WIP on login form').classList).toContain('on');
      const d = el.querySelector('aside.detail')!;
      expect(d.querySelector('.dt')!.textContent).toBe('WIP on login form');
      expect(d.querySelector('.sname')!.textContent).toBe('stash@{0}');
      expect(d.textContent).toContain('on master · 2h ago');
      expect([...d.querySelectorAll('.sact button')].map((b) => b.textContent!.trim())).toEqual(['Apply', 'Pop', 'Drop']);
      expect(d.querySelector('hmx-git-files')).toBeTruthy();
      expect(el.querySelector('.crow.sel')).toBeNull();
      el.querySelector<HTMLElement>('.crow')!.click();
      f.detectChanges();
      expect(el.querySelector('aside.detail .sact')).toBeNull();
      expect(srow(el, 'WIP on login form').classList).not.toContain('on');
    });

    it('double-click applies and says so', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      const t0 = svc.tick();
      srow(el, 'WIP on login form').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await flush(f);
      expect(api.gitStashApply).toHaveBeenCalledWith('w1', H(70), false);
      expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Applied stash@{0}.' });
      expect(svc.tick()).toBeGreaterThan(t0);
    });

    it('right-click offers Apply, Pop and Drop; Pop pops', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      sctx(el, 'spike: retry loop');
      f.detectChanges();
      expect([...el.querySelectorAll('.bmenu .mi')].map((b) => b.textContent!.trim())).toEqual(['Apply', 'Pop', 'Drop']);
      el.querySelectorAll<HTMLButtonElement>('.bmenu .mi')[1].click();
      await flush(f);
      expect(api.gitStashApply).toHaveBeenCalledWith('w1', H(71), true);
      expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Popped stash@{1}.' });
    });

    it('the detail buttons apply and pop', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      srow(el, 'WIP on login form').click();
      await flush(f);
      detailBtn(el, 'Apply').click();
      await flush(f);
      expect(api.gitStashApply).toHaveBeenLastCalledWith('w1', H(70), false);
      detailBtn(el, 'Pop').click();
      await flush(f);
      expect(api.gitStashApply).toHaveBeenLastCalledWith('w1', H(70), true);
      expect(svc.note()?.text).toBe('Popped stash@{0}.');
    });

    it('pop with conflicts keeps the stash and lists the files', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      api.gitStashApply.mockResolvedValueOnce({ conflicts: ['a.ts', 'b.ts'] });
      sctx(el, 'WIP on login form');
      f.detectChanges();
      el.querySelectorAll<HTMLButtonElement>('.bmenu .mi')[1].click();
      await flush(f);
      expect(svc.note()).toMatchObject({ kind: 'err', text: 'Applied with conflicts: a.ts, b.ts. The stash is kept.' });
      expect(shead(el)!.querySelector('.shc')!.textContent).toBe('2');
    });

    it('an apply error goes to the strip', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      api.gitStashApply.mockRejectedValueOnce(new Error('local changes would be overwritten'));
      srow(el, 'WIP on login form').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await flush(f);
      expect(svc.note()).toMatchObject({ kind: 'err', text: 'local changes would be overwritten' });
    });

    it('drop asks first, then drops, says so and closes the open stash', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      srow(el, 'WIP on login form').click();
      await flush(f);
      detailBtn(el, 'Drop').click();
      f.detectChanges();
      expect(api.gitStashDrop).not.toHaveBeenCalled();
      const dlg = el.querySelector('hmx-confirm-dialog')!;
      expect(dlg.querySelector('h2')!.textContent).toBe('Drop stash@{0}?');
      expect(dlg.textContent).toContain('Its changes are lost.');
      expect(dlg.querySelector('.btn.danger')).toBeTruthy();
      api.gitStashList.mockResolvedValue([STASHES[1]]);
      [...dlg.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent!.trim() === 'Drop')!.click();
      await flush(f);
      expect(api.gitStashDrop).toHaveBeenCalledWith('w1', H(70));
      expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Dropped stash@{0}.' });
      expect(shead(el)!.querySelector('.shc')!.textContent).toBe('1');
      expect(el.querySelector('aside.detail .sact')).toBeNull();
      expect(el.querySelector('aside.detail hmx-git-changes')).toBeTruthy();
    });

    it('cancelling the drop drops nothing', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      sctx(el, 'WIP on login form');
      f.detectChanges();
      el.querySelectorAll<HTMLButtonElement>('.bmenu .mi')[2].click();
      f.detectChanges();
      [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Cancel')!.click();
      f.detectChanges();
      expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
      expect(api.gitStashDrop).not.toHaveBeenCalled();
    });
  });

  describe('switching by double-click, Enter and remote rows', () => {
    const dbl = (el: HTMLElement, name: string) => row(el, name).querySelector('.br')!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true }));
    const enter = (el: HTMLElement, name: string) => row(el, name).querySelector('.br')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    const remote = (): GraphDto => ({ ...withFeature(), branches: [...withFeature().branches, { name: 'origin/feat/x', hash: H(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }] });

    it('double-click a local branch switches to it', async () => {
      const { f, el, api, svc } = await setup({ graph: withFeature() });
      dbl(el, 'feature/x');
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feature/x', false);
      expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Switched to feature/x.' });
    });

    it('double-click the current branch does nothing', async () => {
      const { f, el, api } = await setup({ graph: withFeature() });
      dbl(el, 'master');
      await flush(f);
      expect(api.gitSwitchBranch).not.toHaveBeenCalled();
    });

    it('double-click does not leave a multi-select', async () => {
      const { f, el, api } = await setup({ graph: many() });
      tick(el, 'done/a', { ctrlKey: true });
      tick(el, 'done/b', { ctrlKey: true });
      f.detectChanges();
      expect(el.querySelectorAll('.br.picked').length).toBe(2);
      dbl(el, 'done/b');
      await flush(f);
      expect(el.querySelector('.br.picked')).toBeNull();
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'done/b', false);
    });

    it('Enter on a focused row switches, and does not also select it', async () => {
      const { f, el, api } = await setup({ graph: withFeature() });
      enter(el, 'feature/x');
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feature/x', false);
    });

    it('double-click origin/feat/x switches to feat/x', async () => {
      const { f, el, api } = await setup({ graph: remote() });
      expand(el);
      f.detectChanges();
      dbl(el, 'origin/feat/x');
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feat/x', false);
    });

    it('after switching from a remote row the selection follows to the local branch', async () => {
      const { f, el } = await setup({ graph: remote() });
      f.componentInstance['selectedBranch'].set('origin/feat/x');
      expand(el);
      f.detectChanges();
      dbl(el, 'origin/feat/x');
      await flush(f);
      expect(f.componentInstance['selectedBranch']()).toBe('feat/x');
    });

    it('double-click a remote row whose local name is current does nothing', async () => {
      const g = remote();
      g.branches = g.branches.map((b) => (b.name === 'master' ? { ...b, name: 'feat/x' } : b));
      const { f, el, api } = await setup({ graph: g });
      expand(el);
      f.detectChanges();
      dbl(el, 'origin/feat/x');
      await flush(f);
      expect(api.gitSwitchBranch).not.toHaveBeenCalled();
    });

    it('Enter on a remote row switches to its local name', async () => {
      const { f, el, api } = await setup({ graph: remote() });
      expand(el);
      f.detectChanges();
      enter(el, 'origin/feat/x');
      await flush(f);
      expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feat/x', false);
    });

    it('the row dims while switching', async () => {
      const { f, el, api } = await setup({ graph: withFeature() });
      let release!: () => void;
      api.gitSwitchBranch.mockImplementationOnce(() => new Promise<undefined>((r) => (release = () => r(undefined))));
      dbl(el, 'feature/x');
      f.detectChanges();
      expect(row(el, 'feature/x').querySelector('.br')!.classList).toContain('busy');
      release();
      await flush(f);
      expect(row(el, 'feature/x').querySelector('.br')!.classList).not.toContain('busy');
    });

    it('a refusal shows in the strip and keeps the view', async () => {
      const { f, el, api, svc } = await setup({ graph: withFeature() });
      api.gitSwitchBranch.mockRejectedValueOnce(new Error('error: local changes would be overwritten'));
      dbl(el, 'feature/x');
      await flush(f);
      expect(svc.note()).toMatchObject({ kind: 'err', text: 'error: local changes would be overwritten' });
      expect(el.querySelector('.branches')).toBeTruthy();
      expect(el.querySelector('hmx-git-strip')).toBeTruthy();
    });
  });

  describe('a pending stash drop', () => {
    it('is cleared when the stash leaves the list', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      svc.dropAsk.set(STASHES[0]);
      f.detectChanges();
      expect(el.querySelector('hmx-confirm-dialog')).toBeTruthy();
      api.gitStashList.mockResolvedValue([STASHES[1]]);
      svc.tick.update((n) => n + 1);
      await flush(f);
      expect(svc.dropAsk()).toBeNull();
      expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    });

    it('is cleared when the workspace changes', async () => {
      const { f, svc } = await setup({ stashes: STASHES });
      svc.dropAsk.set(STASHES[0]);
      f.componentRef.setInput('workspaceId', 'w2');
      f.detectChanges();
      await flush(f);
      expect(svc.dropAsk()).toBeNull();
    });

    it('confirming does nothing when the stash is no longer listed', async () => {
      const { f, el, api, svc } = await setup({ stashes: STASHES });
      svc.dropAsk.set(STASHES[0]);
      f.detectChanges();
      // A failed reload left the confirm up while the list moved on.
      svc.stashes.set([STASHES[1]]);
      f.detectChanges();
      [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Drop')!.click();
      await flush(f);
      expect(svc.dropAsk()).toBeNull();
      expect(api.gitStashDrop).not.toHaveBeenCalled();
    });

    it('stays while its stash is still listed', async () => {
      const { f, svc } = await setup({ stashes: STASHES });
      svc.dropAsk.set(STASHES[0]);
      svc.tick.update((n) => n + 1);
      await flush(f);
      expect(svc.dropAsk()).toEqual(STASHES[0]);
    });
  });

  it('a merged ticket branch is dimmed and says so in its title', async () => {
    const g: GraphDto = { ...GRAPH, branches: GRAPH.branches.map((b) => (b.name === 'hmux/t-35-prefetch' ? { ...b, ahead: 0 } : b)) };
    const { el } = await setup({ graph: g });
    const t = [...el.querySelectorAll<HTMLElement>('.br')].find((b) => b.textContent!.includes('T-35'))!;
    expect(t.classList).toContain('merged');
    expect(t.title).toBe('hmux/t-35-prefetch · Prefetch git log · merged into master');
  });
});
