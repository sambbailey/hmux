import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from '../api.service';
import { GitNewBranchComponent } from './git-new-branch.component';
import { GitViewService } from './git-view.service';

async function setup(from: string | null = null) {
  const api = { gitSwitchBranch: vi.fn(async (..._a: unknown[]) => undefined) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const svc = TestBed.inject(GitViewService);
  const f = TestBed.createComponent(GitNewBranchComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  const done = vi.fn();
  f.componentInstance.done.subscribe(done);
  const anchor = document.createElement('button');
  document.body.appendChild(anchor);
  svc.askNewBranch(from, anchor);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const input = () => el.querySelector('input') as HTMLInputElement;
  const type = async (v: string) => {
    input().value = v;
    input().dispatchEvent(new Event('input'));
    f.detectChanges();
  };
  const enter = async () => {
    input().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    for (let i = 0; i < 3; i++) {
      await f.whenStable();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
    }
  };
  return { f, el, api, svc, done, input, type, enter, anchor };
}

describe('GitNewBranchComponent', () => {
  it('asks for a name and shows where the branch starts', async () => {
    const { el, input } = await setup();
    expect(el.querySelector('.hmx-pop')).toBeTruthy();
    expect(input().placeholder).toBe('New branch name');
    expect(input().classList).toContain('mono');
    expect(el.querySelector('.from')!.textContent!.trim()).toBe('from HEAD');
  });

  it('names a branch start as is and a commit by its short SHA', async () => {
    expect((await setup('origin/feat/x')).el.querySelector('.from')!.textContent!.trim()).toBe('from origin/feat/x');
    TestBed.resetTestingModule();
    const sha = 'abcdef1234567890abcdef1234567890abcdef12';
    expect((await setup(sha)).el.querySelector('.from')!.textContent!.trim()).toBe('from abcdef1');
  });

  it('enter creates from the given start and says so', async () => {
    const { api, svc, done, type, enter } = await setup('feature/x');
    await type('  spike/new ');
    await enter();
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'spike/new', true, 'feature/x');
    expect(svc.note()).toMatchObject({ kind: 'ok', text: 'Created and switched to spike/new.' });
    expect(svc.newBranch()).toBeNull();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it('from HEAD passes no start commit', async () => {
    const { api, type, enter } = await setup();
    await type('n');
    await enter();
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'n', true, null);
  });

  it('an empty name does nothing', async () => {
    const { api, enter, svc } = await setup();
    await enter();
    expect(api.gitSwitchBranch).not.toHaveBeenCalled();
    expect(svc.newBranch()).not.toBeNull();
  });

  it('git error keeps the popover and the name', async () => {
    const { f, el, api, svc, done, input, type, enter } = await setup();
    api.gitSwitchBranch.mockRejectedValueOnce(new Error("fatal: a branch named 'n' already exists"));
    await type('n');
    await enter();
    expect(svc.note()).toMatchObject({ kind: 'err', text: "fatal: a branch named 'n' already exists" });
    expect(svc.newBranch()).not.toBeNull();
    expect(el.querySelector('.hmx-pop')).toBeTruthy();
    expect(input().value).toBe('n');
    expect(done).not.toHaveBeenCalled();
    f.detectChanges();
  });

  it('Esc closes it and does not reach the screen', async () => {
    const { f, el, svc, input } = await setup();
    document.body.appendChild(el);
    const reached = vi.fn();
    document.body.addEventListener('keydown', reached);
    const ev = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    input().dispatchEvent(ev);
    f.detectChanges();
    expect(svc.newBranch()).toBeNull();
    expect(el.querySelector('.hmx-pop')).toBeNull();
    expect(reached).not.toHaveBeenCalled();
    document.body.removeEventListener('keydown', reached);
  });

  it('a press outside closes it; a press inside does not', async () => {
    const { f, el, svc } = await setup();
    el.querySelector('.hmx-pop')!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    f.detectChanges();
    expect(svc.newBranch()).not.toBeNull();
    document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    f.detectChanges();
    expect(svc.newBranch()).toBeNull();
  });

  it('opens under the anchor', async () => {
    const { svc, anchor } = await setup();
    anchor.getBoundingClientRect = () => ({ left: 30, bottom: 80, top: 60, right: 90, width: 60, height: 20, x: 30, y: 60, toJSON() {} });
    svc.askNewBranch(null, anchor);
    expect(svc.newBranch()).toMatchObject({ from: null, x: 30, y: 84 });
  });

  it('Esc closes it from anywhere while open, even with focus outside', async () => {
    const { f, svc } = await setup();
    (document.activeElement as HTMLElement | null)?.blur();
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    f.detectChanges();
    expect(svc.newBranch()).toBeNull();
  });

  it('near the bottom of the window it opens above the anchor', async () => {
    const { svc, anchor } = await setup();
    const b = window.innerHeight - 6;
    anchor.getBoundingClientRect = () => ({ left: 30, bottom: b, top: b - 20, right: 90, width: 60, height: 20, x: 30, y: b - 20, toJSON() {} });
    svc.askNewBranch(null, anchor);
    const y = svc.newBranch()!.y;
    expect(y).toBeLessThan(b - 20);
    expect(y + 80).toBeLessThanOrEqual(window.innerHeight);
  });
});
