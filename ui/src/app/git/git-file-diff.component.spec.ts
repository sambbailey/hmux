import { TestBed } from '@angular/core/testing';
import { HmuxApi, type GitFileDto } from '../api.service';
import { GitFileDiffComponent, paneOrder } from './git-file-diff.component';
import { GitViewService } from './git-view.service';

const file = (path: string, tracked = true): GitFileDto => ({ path, dir: '', name: path, status: tracked ? 'modified' : 'untracked', added: 1, removed: 0, tracked, origPath: null });

function setup(path = 'b.ts') {
  const api = { gitFileDiff: vi.fn(async (_w: string, _p: string) => ({ oldText: 'one\ntwo\n', newText: 'one\nTWO\n', binary: false, tooLarge: false })) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  TestBed.inject(GitViewService).putStatus('w1', { branch: 'master', detached: false, upstream: null, base: null, ahead: 0, behind: 0, files: [file('new.md', false), file('b.ts'), file('a.ts')] });
  const f = TestBed.createComponent(GitFileDiffComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('path', path);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      f.detectChanges();
    }
  };
  const key = (k: string) => document.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
  return { f, el, api, settle, key };
}

describe('GitFileDiffComponent', () => {
  it('loads the diff under a file header: status, name, folder, +/−, close', async () => {
    const { el, api, settle } = setup();
    await settle();
    expect(api.gitFileDiff).toHaveBeenCalledWith('w1', 'b.ts');
    expect(el.querySelector('.fh .st')!.textContent).toBe('M');
    expect(el.querySelector('.fh .nm')!.textContent).toBe('b.ts');
    expect(el.querySelector('.fh')!.textContent).toContain('+1');
    expect(el.querySelector('.dvh')).toBeNull();
    expect(el.querySelector('.keys')).toBeNull();
    expect(el.querySelector('[title]')).toBeNull();
    expect(el.querySelectorAll('.ln.a').length).toBe(1);
    expect(el.querySelectorAll('.ln.d').length).toBe(1);
  });

  it('Esc and Back go back; arrows step in the pane order', async () => {
    const { f, el, settle, key } = setup('b.ts');
    await settle();
    let backs = 0;
    const steps: string[] = [];
    f.componentInstance.back.subscribe(() => backs++);
    f.componentInstance.step.subscribe((p) => steps.push(p));
    key('ArrowDown');
    key('ArrowUp');
    key('Escape');
    el.querySelector<HTMLButtonElement>('.fh .x')!.click();
    expect(steps).toEqual(['new.md', 'a.ts']);
    expect(backs).toBe(2);
  });

  it('paneOrder: tracked by path, then untracked', () => {
    expect(paneOrder([file('z.md', false), file('b.ts'), file('a.ts')])).toEqual(['a.ts', 'b.ts', 'z.md']);
  });
});
