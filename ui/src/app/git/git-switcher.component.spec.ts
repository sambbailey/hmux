import { TestBed } from '@angular/core/testing';
import { HmuxApi, type BranchDto } from '../api.service';
import { GitSwitcherComponent } from './git-switcher.component';
import { GitViewService } from './git-view.service';

const br = (name: string, current = false, remote = false): BranchDto => ({ name, hash: 'h' + name, remote, current, upstream: null, ahead: 0, behind: 0, timeSecs: 1 });

function setup() {
  const api = { gitSwitchBranch: vi.fn(async (_w: string, _n: string, _c: boolean) => undefined as void) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const fixture = TestBed.createComponent(GitSwitcherComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.componentRef.setInput('branches', [br('feature/a'), br('master', true), br('origin/master', false, true), br('fix/b')]);
  const closed = vi.fn();
  fixture.componentInstance.closed.subscribe(closed);
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const input = el.querySelector<HTMLInputElement>('input')!;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      fixture.detectChanges();
    }
  };
  const type = (v: string) => {
    input.value = v;
    input.dispatchEvent(new Event('input'));
    fixture.detectChanges();
  };
  const key = async (k: string, init: KeyboardEventInit = {}) => {
    input.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, ...init }));
    await settle();
  };
  const names = () => Array.from(el.querySelectorAll('.opt .nm')).map((n) => n.textContent!.trim());
  return { api, fixture, el, input, closed, settle, type, key, names };
}

describe('GitSwitcherComponent', () => {
  it('lists local branches, current first and marked, with the filter focused', async () => {
    const { names, el } = setup();
    expect(names()).toEqual(['master', 'feature/a', 'fix/b']);
    expect(el.querySelector('.opt.cur')?.textContent).toContain('master');
    await new Promise((r) => setTimeout(r, 0));
    expect(document.activeElement).toBe(el.querySelector('input'));
  });

  it('filters, arrows and Enter switch', async () => {
    const { api, names, type, key, closed } = setup();
    type('f');
    expect(names()).toEqual(['feature/a', 'fix/b']);
    await key('ArrowDown');
    await key('Enter');
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'fix/b', false);
    expect(closed).toHaveBeenCalled();
  });

  it('Enter on the current branch just closes', async () => {
    const { api, key, closed } = setup();
    await key('Enter');
    expect(api.gitSwitchBranch).not.toHaveBeenCalled();
    expect(closed).toHaveBeenCalled();
  });

  it('with no local branches and an empty filter there is no Create row', async () => {
    const { fixture, el } = setup();
    fixture.componentRef.setInput('branches', [br('origin/master', false, true)]);
    fixture.detectChanges();
    expect(el.querySelector('.create')).toBeNull();
    expect(el.querySelector('.none')!.textContent).toBe('No branches');
  });

  it('cmd+Enter creates the typed name from HEAD', async () => {
    const { api, type, key, closed, el } = setup();
    type('brand-new');
    expect(el.querySelector('.create')?.textContent).toContain('Create branch "brand-new"');
    await key('Enter', { metaKey: true });
    expect(api.gitSwitchBranch).toHaveBeenCalledWith('w1', 'brand-new', true);
    expect(closed).toHaveBeenCalled();
  });

  it('a failed switch keeps it open and leaves the error in the strip', async () => {
    const { api, key, closed, type } = setup();
    api.gitSwitchBranch.mockRejectedValueOnce('error: local changes would be overwritten');
    type('fe');
    await key('Enter');
    expect(closed).not.toHaveBeenCalled();
    expect(TestBed.inject(GitViewService).note()).toMatchObject({ kind: 'err' });
  });

  it('Esc closes', async () => {
    const { key, closed } = setup();
    await key('Escape');
    expect(closed).toHaveBeenCalled();
  });
});
