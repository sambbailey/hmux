import { TestBed } from '@angular/core/testing';
import { HmuxApi, type BranchDto } from '../api.service';
import { GitBranchPickerComponent, localName, pickRows } from './git-branch-picker.component';
import { GitViewService } from './git-view.service';

const now = Date.now();
const br = (name: string, over: Partial<BranchDto> = {}): BranchDto => ({ name, hash: 'h', remote: false, current: false, upstream: null, ahead: 0, behind: 0, timeSecs: Math.floor(now / 1000) - 3600, ...over });
const branches = [
  br('master', { current: true, timeSecs: Math.floor(now / 1000) - 60 }),
  br('feat/old', { timeSecs: Math.floor(now / 1000) - 86400 * 3 }),
  br('feat/new', { ahead: 2 }),
  br('origin/HEAD', { remote: true }),
  br('origin/master', { remote: true }),
  br('origin/feat/remote-only', { remote: true }),
];

describe('pickRows', () => {
  it('lists local newest first, then remotes without a local copy', () => {
    expect(pickRows(branches, '', now).map((r) => [r.kind, r.name, r.meta])).toEqual([
      ['local', 'master', '1m'],
      ['local', 'feat/new', '1h · ↑2'],
      ['local', 'feat/old', '3d'],
      ['remote', 'origin/feat/remote-only', '1h'],
    ]);
  });

  it('typing filters and offers Create first, unless the name is already a local branch', () => {
    expect(pickRows(branches, 'feat', now).map((r) => [r.kind, r.name])).toEqual([
      ['create', 'feat'],
      ['local', 'feat/new'],
      ['local', 'feat/old'],
      ['remote', 'origin/feat/remote-only'],
    ]);
    expect(pickRows(branches, 'feat/new', now)[0].kind).toBe('local');
  });

  it('localName strips the remote', () => {
    expect(localName('origin/feat/x')).toBe('feat/x');
  });
});

function setup() {
  const api = {
    gitGraph: vi.fn(async () => ({ defaultBranch: 'master', more: false, commits: [], tags: [], branches })),
    gitSwitchBranch: vi.fn(async () => undefined as void),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(GitBranchPickerComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('current', 'master');
  const closed: number[] = [];
  f.componentInstance.closed.subscribe(() => closed.push(1));
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      f.detectChanges();
    }
  };
  const input = () => el.querySelector<HTMLInputElement>('input')!;
  const type = async (v: string) => {
    input().value = v;
    input().dispatchEvent(new Event('input'));
    await settle();
  };
  const key = async (k: string, meta = false) => {
    input().dispatchEvent(new KeyboardEvent('keydown', { key: k, metaKey: meta, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, api, settle, type, key, closed, svc: TestBed.inject(GitViewService) };
}

describe('GitBranchPickerComponent', () => {
  it('Enter switches to the first match, not Create', async () => {
    const { api, settle, type, key, closed } = setup();
    await settle();
    await type('old');
    await key('Enter');
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feat/old', false);
    expect(closed.length).toBe(1);
  });

  it('Cmd+Enter creates the typed name from the current branch', async () => {
    const { el, api, settle, type, key } = setup();
    await settle();
    await type('feat/brand-new');
    expect(el.querySelector('.opt.create')!.textContent).toContain('from master');
    await key('Enter', true);
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feat/brand-new', true);
  });

  it('a remote branch is checked out by its local name', async () => {
    const { el, api, settle } = setup();
    await settle();
    const remote = Array.from(el.querySelectorAll<HTMLButtonElement>('.opt')).find((b) => b.textContent!.includes('remote-only'))!;
    remote.click();
    await settle();
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'feat/remote-only', false);
  });

  it('shows section captions and Esc closes', async () => {
    const { el, settle, key, closed } = setup();
    await settle();
    expect(Array.from(el.querySelectorAll('.cap')).map((c) => c.textContent)).toEqual(['Branches', 'Remote']);
    await key('Escape');
    expect(closed.length).toBe(1);
  });

  it('a failed switch keeps the picker open', async () => {
    const { api, settle, type, key, closed, svc } = setup();
    api.gitSwitchBranch.mockRejectedValueOnce(new Error('local changes would be overwritten'));
    await settle();
    await type('old');
    await key('Enter');
    expect(closed.length).toBe(0);
    expect(svc.note()?.text).toContain('local changes');
  });
});
