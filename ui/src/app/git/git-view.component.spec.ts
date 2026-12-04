import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { GraphCommitDto, GraphDto, HmuxApi, TicketDto } from '../api.service';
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

async function setup(opts: { dirty?: boolean; graph?: GraphDto | null } = {}) {
  const api = {
    gitGraph: vi.fn(async () => (opts.graph === undefined ? GRAPH : opts.graph)),
    gitStatus: vi.fn(async () => ({ branch: 'master', detached: false, upstream: 'origin/master', base: 'origin/master', ahead: 0, behind: 0, files: opts.dirty ? [{ path: 'a', dir: '', name: 'a', status: 'modified', added: 1, removed: 0, tracked: true, origPath: null }] : [] })),
    gitLog: vi.fn(async () => ({ commits: [], total: 0 })),
    gitCommitFiles: vi.fn(async () => [{ path: 'src/a.ts', status: 'M', old: 'x\n', new: 'y\n' }]),
    gitDeleteBranch: vi.fn(async () => H(9)),
    gitRestoreBranch: vi.fn(async () => undefined),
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

  it('local branches other than HEAD and the default can be deleted, with Undo', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    const rows = [...el.querySelectorAll('.brw')];
    const names = rows.map((r) => r.querySelector('.bn')!.textContent);
    expect(names).toEqual(['master', 'feature/x']);
    expect(rows[0].querySelector('.bdel')).toBeNull();
    (rows[1].querySelector('.bdel') as HTMLButtonElement).click();
    f.detectChanges();
    const confirm = el.querySelector('.bconfirm')!;
    expect(confirm.textContent).toContain('Delete feature/x?');
    expect(confirm.textContent).toContain('2 commits are not on master.');
    (confirm.querySelector('.bbtn.danger') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitDeleteBranch).toHaveBeenCalledWith('w1', 'feature/x');
    expect(el.querySelector('.btoast')!.textContent).toContain('Deleted feature/x.');
    (el.querySelector('.btoast .bbtn') as HTMLButtonElement).click();
    await flush(f);
    expect(api.gitRestoreBranch).toHaveBeenCalledWith('w1', 'feature/x', H(9));
    expect(el.querySelector('.btoast')).toBeNull();
  });

  it('ticket branches have no delete; Cancel closes the confirm', async () => {
    const { f, el, api } = await setup({ graph: withFeature() });
    expect(el.textContent).toContain('T-35');
    expect(el.querySelectorAll('.bdel').length).toBe(1);
    (el.querySelector('.bdel') as HTMLButtonElement).click();
    f.detectChanges();
    [...el.querySelectorAll<HTMLButtonElement>('.bconfirm .bbtn')].find((b) => b.textContent!.includes('Cancel'))!.click();
    f.detectChanges();
    expect(el.querySelector('.bconfirm')).toBeNull();
    expect(api.gitDeleteBranch).not.toHaveBeenCalled();
  });
});
