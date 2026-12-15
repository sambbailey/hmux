import { TestBed } from '@angular/core/testing';
import { HmuxApi, type FileChangeDto, type GitCommitDto } from '../api.service';
import { GitCommitViewComponent, commitFile } from './git-commit-view.component';

const commit: GitCommitDto = { hash: 'a60a8a8' + '0'.repeat(33), short: 'a60a8a8', subject: 'fix(git): History tab shows the whole branch', author: 'Sam Bailey', timeSecs: Math.floor(Date.now() / 1000) - 720 };
const files: FileChangeDto[] = [
  { path: 'crates/hmux-runtime/src/api/git.rs', status: 'M', old: 'a\nb\nc\n', new: 'a\nB\nc\nd\n' },
  { path: 'ui/src/app/git/new.spec.ts', status: 'A', old: null, new: 'one\ntwo\n' },
  { path: 'logo.png', status: 'M', old: null, new: null },
];

function setup() {
  const api = { gitCommitFiles: vi.fn(async () => structuredClone(files)) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(GitCommitViewComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('commit', commit);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 0));
      f.detectChanges();
    }
  };
  const key = (k: string) => document.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
  const heads = () => Array.from(el.querySelectorAll<HTMLButtonElement>('.fh'));
  return { f, el, api, settle, key, heads };
}

describe('commitFile', () => {
  it('works out rows and +/- from old and new text', () => {
    const m = commitFile(files[0]);
    expect([m.name, m.dir, m.status, m.added, m.removed]).toEqual(['git.rs', 'crates/hmux-runtime/src/api', 'M', 2, 1]);
    expect(commitFile(files[1])).toMatchObject({ status: 'A', added: 2, removed: 0 });
    expect(commitFile(files[2]).note).toBe('Binary file.');
  });
});

describe('GitCommitViewComponent', () => {
  it('shows the commit header with totals, and one section per file, the first open', async () => {
    const { el, api, settle, heads } = setup();
    await settle();
    expect(api.gitCommitFiles).toHaveBeenCalledWith('w1', commit.hash);
    expect(el.querySelector('.av')!.textContent).toBe('SB');
    expect(el.querySelector('.subj')!.textContent).toContain('History tab');
    expect(el.querySelector('.sha')!.textContent).toContain('a60a8a8');
    expect(el.querySelector('.cnt')!.textContent).toBe('3 files');
    expect(el.querySelector('.acts')!.textContent).toContain('+4');
    expect(heads().map((h) => h.querySelector('.nm')!.textContent)).toEqual(['git.rs', 'new.spec.ts', 'logo.png']);
    expect(heads().map((h) => h.getAttribute('aria-expanded'))).toEqual(['true', 'false', 'false']);
    expect(el.querySelectorAll('hmx-git-diff').length).toBe(1);
  });

  it('a file header folds and unfolds its diff', async () => {
    const { el, settle, heads } = setup();
    await settle();
    heads()[1].click();
    await settle();
    expect(el.querySelectorAll('hmx-git-diff').length).toBe(2);
    heads()[0].click();
    await settle();
    expect(heads().map((h) => h.getAttribute('aria-expanded'))).toEqual(['false', 'true', 'false']);
  });

  it('arrows open the next file; Esc and × close', async () => {
    const { f, el, settle, key, heads } = setup();
    await settle();
    let closed = 0;
    f.componentInstance.closed.subscribe(() => closed++);
    key('ArrowDown');
    await settle();
    expect(heads()[1].getAttribute('aria-expanded')).toBe('true');
    expect(heads()[1].classList).toContain('cur');
    key('Escape');
    el.querySelector<HTMLButtonElement>('.x')!.click();
    expect(closed).toBe(2);
  });
});
