import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { GraphCommitDto, GraphDto, HmuxApi, StashDto, TicketDto } from '../api.service';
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

async function setup(opts: { dirty?: boolean; graph?: GraphDto | null; stashes?: StashDto[] } = {}) {
  const api = {
    gitGraph: vi.fn(async () => (opts.graph === undefined ? GRAPH : opts.graph)),
    gitStatus: vi.fn(async () => ({ branch: 'master', detached: false, upstream: 'origin/master', base: 'origin/master', ahead: 0, behind: 0, files: opts.dirty ? [{ path: 'a', dir: '', name: 'a', status: 'modified', added: 1, removed: 0, tracked: true, origPath: null }] : [] })),
    gitLog: vi.fn(async () => ({ commits: [], total: 0 })),
    gitCommitFiles: vi.fn(async () => [{ path: 'src/a.ts', status: 'M', old: 'x\n', new: 'y\n' }]),
    gitDeleteBranches: vi.fn(async (_w: string, names: string[]) => names.map((name) => ({ name, hash: H(9) as string | null, error: null as string | null }))),
    gitRestoreBranch: vi.fn(async () => undefined),
    gitStashList: vi.fn(async (_w: string) => opts.stashes ?? ([] as StashDto[])),
    gitStashApply: vi.fn(async (_w: string, _h: string, _p: boolean) => ({ conflicts: [] as string[] })),
    gitStashDrop: vi.fn(async (_w: string, _h: string) => undefined),
    gitMergePreview: vi.fn(async (_w: string, source: string) => ({ source, target: 'master', commits: 2, fastForward: false })),
    gitMergeBranch: vi.fn(async (_w: string, _s: string) => ({ conflicts: [] as string[] })),
    gitMergeStatus: vi.fn(async (_w: string) => null as string[] | null),
    gitMergeAbort: vi.fn(async (_w: string) => undefined),
    gitRenameBranch: vi.fn(async (_w: string, _o: string, _n: string) => undefined),
    gitDeleteRemoteBranch: vi.fn(async (_w: string, _n: string) => undefined),
    boardState: vi.fn(async () => ({ tickets: [ticket(35, 'hmux/t-35-prefetch', 'Prefetch git log'), ticket(39, null, 'Notification opens ticket')] })),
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
  it('lists every commit with a graph, refs and ticket numbers', async () => {
    const { el } = await setup();
    const rows = [...el.querySelectorAll('.crow')];
    expect(rows.map((r) => r.querySelector('.subj')!.textContent)).toEqual(['Refresh cached log', 'T-39: notification opens the ticket', 'Initial commit']);
    expect(rows[0].querySelector('.ref')!.textContent).toBe('T-35');
    expect(rows[0].querySelector('.tk')!.textContent).toBe('T-35');
    expect(rows[1].querySelector('.tk')!.textContent).toBe('T-39');
    expect(rows[1].querySelector('.ref.remote')!.textContent).toBe('origin/master');
    expect(rows[2].querySelector('.ref.tag')!.textContent).toBe('v1');
    expect(rows.every((r) => r.querySelector('svg.g circle'))).toBe(true);
  });

  it('names ticket branches by ticket in the sidebar', async () => {
    const { el } = await setup();
    const side = el.querySelector('.branches')!;
    const heads = [...side.querySelectorAll('.sh')].map((h) => h.textContent);
    expect(heads).toEqual(['Local', 'Tickets', 'Remote', 'Tags']);
    const t = [...side.querySelectorAll('.br')].find((b) => b.textContent!.includes('T-35'))!;
    expect(t.textContent).toContain('In progress');
    expect(t.textContent).toContain('↑1 ↓1');
  });

  it('opens on HEAD and shows the picked commit with its files', async () => {
    const { f, el, api } = await setup();
    expect(el.querySelector('.crow.sel .subj')!.textContent).toContain('T-39');
    expect(api.gitCommitFiles).toHaveBeenCalledWith('w1', H(2));
    (el.querySelectorAll('.crow')[0] as HTMLElement).click();
    await flush(f);
    expect(el.querySelector('.dt')!.textContent).toBe('Refresh cached log');
    expect(el.querySelector('.detail hmx-file-diffs .path')!.textContent).toBe('src/a.ts');
    expect(el.querySelector('.tchip')!.textContent).toContain('Prefetch git log');
  });

  it('a ticket chip asks to open the ticket', async () => {
    const { f, el } = await setup();
    const got: number[] = [];
    f.componentInstance.openTicket.subscribe((id) => got.push(id));
    (el.querySelectorAll('.crow')[0] as HTMLElement).click();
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

  it('shows uncommitted changes on top, and clicking them opens Changes', async () => {
    const { f, el, svc } = await setup({ dirty: true });
    const first = el.querySelector('.crow') as HTMLElement;
    expect(first.classList).toContain('working');
    first.click();
    await flush(f);
    expect(svc.tab()).toBe('changes');
    expect(el.querySelector('hmx-git-panel.embedded')).toBeTruthy();
    expect(el.querySelector('.branches')).toBeNull();
  });

  it('current-branch scope hides commits not reachable from HEAD', async () => {
    const { f, el } = await setup();
    const seg = [...el.querySelectorAll<HTMLButtonElement>('.seg button')];
    expect(seg[1].textContent).toBe('Current');
    seg[1].click();
    await flush(f);
    expect([...el.querySelectorAll('.crow .subj')].map((s) => s.textContent)).toEqual(['T-39: notification opens the ticket', 'Initial commit']);
  });

  it('says so when the folder is not a repo', async () => {
    const { el } = await setup({ graph: null });
    expect(el.textContent).toContain('not a git repository');
  });

  it('arrow keys move the selection', async () => {
    const { f, el } = await setup();
    el.querySelector('.log')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown' }));
    await flush(f);
    expect(el.querySelector('.crow.sel .subj')!.textContent).toBe('Initial commit');
  });

  const many = (): GraphDto => ({
    ...GRAPH,
    branches: [
      ...GRAPH.branches,
      { name: 'feature/x', hash: H(1), remote: false, current: false, upstream: null, ahead: 2, behind: 0, timeSecs: 3 },
      { name: 'done/a', hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 2 },
      { name: 'done/b', hash: H(1), remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 },
    ],
  });
  const row = (el: HTMLElement, name: string) => [...el.querySelectorAll('.brw')].find((r) => r.querySelector('.bn')!.textContent === name) as HTMLElement;
  const tick = (el: HTMLElement, name: string, mods: { shiftKey?: boolean; ctrlKey?: boolean; metaKey?: boolean } = {}) => row(el, name).querySelector('.br')!.dispatchEvent(new MouseEvent('click', { bubbles: true, ...mods }));
  const rclick = (el: HTMLElement, name: string) => row(el, name).querySelector('.br')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10, button: 2 }));

  it('current and default branches cannot be selected or deleted', async () => {
    const { el } = await setup({ graph: withFeature() });
    expect(row(el, 'master').querySelector('.bdel')).toBeNull();
    tick(el, 'master', { ctrlKey: true });
    rclick(el, 'master');
    expect(el.querySelector('.bmenu')).toBeNull();
    expect(el.querySelector('.bsel')).toBeNull();
  });

  it('cmd-click selection includes the open branch, top-to-bottom and bottom-to-top', async () => {
    const { f, el } = await setup({ graph: many() });
    const picked = () => [...el.querySelectorAll('.br.picked .bn')].map((n) => n.textContent);
    tick(el, 'feature/x');
    tick(el, 'done/b', { metaKey: true });
    f.detectChanges();
    expect(picked()).toEqual(['feature/x', 'done/b']);
    tick(el, 'done/a');
    tick(el, 'feature/x', { metaKey: true });
    f.detectChanges();
    expect(picked()).toEqual(['feature/x', 'done/a']);
  });

  it('a single unmerged branch asks in a modal, lists the commit count, and Undo restores it', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    (row(el, 'feature/x').querySelector('.bdel') as HTMLButtonElement).click();
    f.detectChanges();
    const dlg = el.querySelector('hmx-confirm-dialog')!;
    expect(dlg.classList).toContain('hmx-modal-backdrop');
    expect(dlg.textContent).toContain('feature/x');
    expect(dlg.textContent).toContain('2 commits not on master');
    expect(api.gitDeleteBranches).not.toHaveBeenCalled();
    ([...dlg.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['feature/x']);
    expect(el.querySelector('.btoast')!.textContent).toContain('Deleted feature/x.');
    (el.querySelector('.btoast .bbtn') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitRestoreBranch).toHaveBeenCalledWith('w1', 'feature/x', H(9));
    expect(el.querySelector('.btoast')).toBeNull();
  });

  it('Cancel closes the modal without deleting', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    (el.querySelector('.bdel') as HTMLButtonElement).click();
    f.detectChanges();
    ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Cancel'))!.click();
    f.detectChanges();
    expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    expect(api.gitDeleteBranches).not.toHaveBeenCalled();
  });

  it('a single fully merged branch deletes immediately, no modal', async () => {
    const { f, el, api } = await setup({ graph: many() });
    (row(el, 'done/a').querySelector('.bdel') as HTMLButtonElement).click();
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
    (el.querySelector('.bmenu button') as HTMLButtonElement).click();
    f.detectChanges();
    const dlg = el.querySelector('hmx-confirm-dialog')!;
    expect(dlg.textContent).toContain('Delete 2 branches?');
    ([...dlg.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitDeleteBranches).toHaveBeenCalledWith('w1', ['feature/x', 'done/b']);
    expect(el.querySelector('.btoast')!.textContent).toContain('Deleted 2 branches.');
    (el.querySelector('.btoast .bbtn') as HTMLButtonElement).click();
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
    (el.querySelector('.bmenu button') as HTMLButtonElement).click();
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
    expect(el.querySelector('.bmenu')!.textContent).toContain('Delete branch');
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
    (el.querySelector('.bmenu button') as HTMLButtonElement).click();
    f.detectChanges();
    ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Delete'))!.click();
    await flush(f);
    expect(el.textContent).toContain("done/b: 'done/b' is checked out in another worktree");
    expect(el.querySelector('.btoast')!.textContent).toContain('Deleted done/a.');
  });

  it('local branch rows badge merged vs unmerged with a commit-count tooltip', async () => {
    const { el } = await setup({ graph: many() });
    const badge = (n: string) => row(el, n).querySelector('.mbadge') as HTMLElement | null;
    expect(badge('master')).toBeNull();
    expect(badge('feature/x')!.textContent).toBe('unmerged');
    expect(badge('feature/x')!.title).toBe('2 commits not on master');
    expect(badge('done/a')!.textContent).toBe('merged');
    expect(badge('done/a')!.title).toContain('Merged');
    const t = [...el.querySelectorAll('.br')].find((b) => b.textContent!.includes('T-35'))!;
    expect(t.querySelector('.mbadge')!.getAttribute('title')).toBe('1 commit not on master');
    const remote = [...el.querySelectorAll('.br')].find((b) => b.textContent!.includes('origin/master'))!;
    expect(remote.querySelector('.mbadge')).toBeNull();
  });

  describe('sidebar filter', () => {
    const tagged = (): GraphDto => ({
      ...many(),
      tags: Array.from({ length: 12 }, (_, i) => ({ name: `v${i + 1}`, hash: H(3), timeSecs: 1 })),
    });
    const type = async (f: Parameters<typeof flush>[0], el: HTMLElement, v: string) => {
      const input = el.querySelector('.bfin') as HTMLInputElement;
      input.value = v;
      input.dispatchEvent(new Event('input'));
      await flush(f);
    };
    const names = (el: HTMLElement) => [...el.querySelectorAll('.branches .bn')].map((n) => n.textContent);

    it('narrows Local, Remote and Tags by substring and shows a count', async () => {
      const { f, el } = await setup({ graph: tagged() });
      await type(f, el, 'DONE');
      expect(names(el)).toEqual(['done/a', 'done/b']);
      expect(el.querySelector('.bfc')!.textContent).toBe('2 matches');
      await type(f, el, 'origin');
      expect(names(el)).toEqual(['origin/master']);
      expect(el.querySelector('.bfc')!.textContent).toBe('1 match');
      expect([...el.querySelectorAll('.sh')].map((h) => h.textContent)).toEqual(['Remote']);
      await type(f, el, 'v1');
      expect(names(el)).toEqual(['v1', 'v10', 'v11', 'v12']);
    });

    it('matches a ticket branch by T-n and by title', async () => {
      const { f, el } = await setup();
      await type(f, el, 't-35');
      expect(names(el)).toEqual(['T-35']);
      await type(f, el, 'prefetch git');
      expect(names(el)).toEqual(['T-35']);
      await type(f, el, 'nothing-like-this');
      expect(names(el)).toEqual([]);
      expect(el.querySelector('.bnone')!.textContent).toContain('No matches');
    });

    it('Esc clears the filter without closing the view', async () => {
      const { f, el } = await setup();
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

    it('tags are no longer capped at 8: expandable', async () => {
      const { f, el } = await setup({ graph: tagged() });
      const tags = () => [...el.querySelectorAll('.branches .bn.muted')].length;
      expect(tags()).toBe(8);
      const more = [...el.querySelectorAll<HTMLButtonElement>('.branches .bbtn')].find((b) => b.textContent!.includes('Show all 12'))!;
      more.click();
      await flush(f);
      expect(tags()).toBe(12);
    });
  });

  describe('deleting remote and ticket branches', () => {
    const withRemote = (): GraphDto => ({
      ...GRAPH,
      branches: [...GRAPH.branches, { name: 'origin/feat/x', hash: H(1), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }, { name: 'origin/HEAD', hash: H(2), remote: true, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: 1 }],
    });
    const remoteRow = (el: HTMLElement, name: string) => [...el.querySelectorAll('.brw')].find((r) => r.querySelector('.bn')!.textContent === name) as HTMLElement;
    const confirm = (el: HTMLElement, label: string) => ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === label))!;

    it('never offers to delete the default branch or the remote HEAD', async () => {
      const { el } = await setup({ graph: withRemote() });
      expect(remoteRow(el, 'origin/master').querySelector('.bdel')).toBeNull();
      expect(remoteRow(el, 'origin/HEAD').querySelector('.bdel')).toBeNull();
      expect(remoteRow(el, 'origin/feat/x').querySelector('.bdel')).toBeTruthy();
    });

    it('a remote branch is deleted only after the modal confirms', async () => {
      const { f, el, api } = await setup({ graph: withRemote() });
      (remoteRow(el, 'origin/feat/x').querySelector('.bdel') as HTMLButtonElement).click();
      f.detectChanges();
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
      (remoteRow(el, 'origin/feat/x').querySelector('.bdel') as HTMLButtonElement).click();
      f.detectChanges();
      confirm(el, 'Delete from remote').click();
      await flush(f);
      expect(el.querySelector('.error')!.textContent).toContain('Permission denied');
    });

    it('a ticket branch always asks, and warns when the ticket is still active', async () => {
      const { f, el, api } = await setup();
      const t = remoteRow(el, 'T-35');
      (t.querySelector('.bdel') as HTMLButtonElement).click();
      f.detectChanges();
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
      (row(el, name).querySelector('.bren') as HTMLButtonElement).click();
      await flush(f);
      return el.querySelector('.bren-in') as HTMLInputElement;
    };

    it('the default branch has no rename button', async () => {
      const { el } = await setup({ graph: many() });
      expect(row(el, 'master').querySelector('.bren')).toBeNull();
      expect(row(el, 'feature/x').querySelector('.bren')).toBeTruthy();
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
      expect(el.querySelector('.error')!.textContent).toContain("already exists");
    });
  });

  describe('merge', () => {
    const pick = async (f: Parameters<typeof flush>[0], el: HTMLElement, name: string) => {
      (row(el, name).querySelector('.br') as HTMLButtonElement).click();
      await flush(f);
    };
    const go = (el: HTMLElement) => el.querySelector('.bmergego') as HTMLButtonElement | null;
    const confirm = (el: HTMLElement) => [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === 'Merge')!;

    it('offers merging the picked branch, never the checked-out one', async () => {
      const { f, el } = await setup({ graph: many() });
      expect(go(el)).toBeNull();
      await pick(f, el, 'master');
      expect(go(el)).toBeNull();
      await pick(f, el, 'feature/x');
      expect(go(el)!.textContent).toContain('Merge feature/x into master');
    });

    it('the modal shows source, target and commit count before merging', async () => {
      const { f, el, api } = await setup({ graph: many() });
      await pick(f, el, 'feature/x');
      go(el)!.click();
      await flush(f);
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
      await pick(f, el, 'feature/x');
      go(el)!.click();
      await flush(f);
      api.gitMergeBranch.mockResolvedValueOnce({ conflicts: ['a.txt', 'src/b.ts'] });
      api.gitMergeStatus.mockResolvedValue(['a.txt', 'src/b.ts']);
      confirm(el).click();
      await flush(f);
      const box = el.querySelector('.bmerge')!;
      expect(box.textContent).toContain('a.txt');
      expect(box.textContent).toContain('src/b.ts');
      expect(go(el)!.disabled).toBe(true);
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
      await pick(f, el, 'feature/x');
      go(el)!.click();
      await flush(f);
      api.gitMergeBranch.mockRejectedValueOnce(new Error('error: Your local changes to the following files would be overwritten by merge:\n\ta.txt'));
      confirm(el).click();
      await flush(f);
      expect(el.querySelector('.error')!.textContent).toContain('would be overwritten by merge');
      expect(el.querySelector('.bmerge')).toBeNull();
    });
  });

  describe('stashes', () => {
    const STASHES: StashDto[] = [
      { name: 'stash@{0}', hash: H(70), message: 'half-done filter', branch: 'master', timeSecs: 5 },
      { name: 'stash@{1}', hash: H(71), message: 'spike', branch: 'feature/x', timeSecs: 4 },
    ];
    const open = async (f: Parameters<typeof flush>[0], el: HTMLElement, i = 0) => {
      ([...el.querySelectorAll('.br.stash')][i] as HTMLButtonElement).click();
      await flush(f);
    };
    const act = (el: HTMLElement, label: string) => [...el.querySelectorAll<HTMLButtonElement>('.sacts button')].find((b) => b.textContent!.trim().startsWith(label))!;

    it('lists stashes with message, branch and age; hidden when there are none', async () => {
      const none = await setup();
      expect(none.el.querySelector('.br.stash')).toBeNull();
      TestBed.resetTestingModule();
      const { el } = await setup({ stashes: STASHES });
      const rows = [...el.querySelectorAll('.br.stash')];
      expect(rows.map((r) => r.querySelector('.bn')!.textContent)).toEqual(['half-done filter', 'spike']);
      expect(rows[1].querySelector('.bc')!.textContent).toContain('feature/x');
      expect([...el.querySelectorAll('.sh')].map((h) => h.textContent)).toContain('Stashes');
    });

    it("shows a stash's diff in the file view", async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      await open(f, el, 1);
      expect(api.gitCommitFiles).toHaveBeenCalledWith('w1', H(71));
      expect(el.querySelector('.dt')!.textContent).toBe('spike');
      expect(el.querySelector('.detail hmx-file-diffs .path')!.textContent).toBe('src/a.ts');
    });

    it('the filter narrows stashes too', async () => {
      const { f, el } = await setup({ stashes: STASHES });
      const input = el.querySelector('.bfin') as HTMLInputElement;
      input.value = 'spike';
      input.dispatchEvent(new Event('input'));
      await flush(f);
      expect([...el.querySelectorAll('.br.stash')].length).toBe(1);
    });

    it('apply and pop call the API for that stash', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      await open(f, el);
      act(el, 'Apply').click();
      await flush(f);
      expect(api.gitStashApply).toHaveBeenCalledWith('w1', H(70), false);
      act(el, 'Pop').click();
      await flush(f);
      expect(api.gitStashApply).toHaveBeenLastCalledWith('w1', H(70), true);
    });

    it('a conflict is listed and says the stash was kept', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      await open(f, el);
      api.gitStashApply.mockResolvedValueOnce({ conflicts: ['a.txt'] });
      act(el, 'Pop').click();
      await flush(f);
      const box = el.querySelector('.bmerge')!;
      expect(box.textContent).toContain('Stash pop has conflicts');
      expect(box.textContent).toContain('a.txt');
      expect(box.textContent).toContain('stash was kept');
      expect(el.querySelectorAll('.br.stash').length).toBe(2);
    });

    it('git refusing an apply shows its message', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      await open(f, el);
      api.gitStashApply.mockRejectedValueOnce(new Error('error: Your local changes to the following files would be overwritten by merge:\n\ta.txt'));
      act(el, 'Apply').click();
      await flush(f);
      expect(el.querySelector('.error')!.textContent).toContain('would be overwritten');
    });

    it('drop asks in the modal first', async () => {
      const { f, el, api } = await setup({ stashes: STASHES });
      await open(f, el, 1);
      act(el, 'Drop').click();
      f.detectChanges();
      const dlg = el.querySelector('hmx-confirm-dialog')!;
      expect(dlg.textContent).toContain('spike');
      expect(api.gitStashDrop).not.toHaveBeenCalled();
      ([...dlg.querySelectorAll('button')].find((b) => b.textContent === 'Cancel') as HTMLButtonElement).click();
      f.detectChanges();
      expect(api.gitStashDrop).not.toHaveBeenCalled();
      act(el, 'Drop').click();
      f.detectChanges();
      ([...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent === 'Drop stash'))!.click();
      await flush(f);
      expect(api.gitStashDrop).toHaveBeenCalledWith('w1', H(71));
    });
  });
});
