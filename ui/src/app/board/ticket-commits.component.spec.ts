import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { FileChangeDto, HmuxApi, TicketCommitsDto } from '../api.service';
import { TicketCommitsComponent } from './ticket-commits.component';

const NOW_SECS = Math.floor(Date.now() / 1000);

const COMMITS: TicketCommitsDto = {
  baseShort: '2edd2fa',
  uncommitted: [1, 4, 0],
  commits: [
    { hash: 'a41c9e2aaaa', short: 'a41c9e2', subject: 'Refresh log on branch change', timeSecs: NOW_SECS - 180, files: 2, additions: 27, deletions: 6 },
    { hash: '7f03b5dbbbb', short: '7f03b5d', subject: 'Prefetch log on mount', timeSecs: NOW_SECS - 360, files: 1, additions: 61, deletions: 14 },
  ],
};
const CHANGES: FileChangeDto[] = [
  { path: 'ui/src/app/git/git-pill.component.ts', status: 'M', old: 'one\ntwo', new: 'one\nthree' },
  { path: 'logo.png', status: 'A', old: null, new: null },
];

async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
}

async function setup(data: TicketCommitsDto = COMMITS) {
  const api = {
    ticketCommits: vi.fn(async () => data),
    ticketCommitChanges: vi.fn(async () => CHANGES),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(TicketCommitsComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticketId', 35);
  f.componentRef.setInput('branch', 'hmux/t-35');
  f.detectChanges();
  await flush(f);
  return { f, el: f.nativeElement as HTMLElement, api };
}

describe('TicketCommitsComponent', () => {
  it('lists uncommitted work, then commits newest first, then the base', async () => {
    const { el, api } = await setup();
    expect(api.ticketCommits).toHaveBeenCalledWith('w1', 35);
    expect(el.querySelector('.branch')!.textContent).toContain('hmux/t-35');
    const subjects = [...el.querySelectorAll('.subject')].map((s) => s.textContent);
    expect(subjects).toEqual(['Uncommitted changes', 'Refresh log on branch change', 'Prefetch log on mount']);
    expect(el.querySelector('.base')!.textContent).toContain('2edd2fa');
  });

  it('says so when there is nothing on the branch', async () => {
    const { el } = await setup({ baseShort: 'abc1234', commits: [], uncommitted: null });
    expect(el.textContent).toContain('No commits yet.');
  });

  it('opens every commit to its files by default, and a file to its inline diff', async () => {
    const { f, el, api } = await setup();
    await flush(f);
    expect(api.ticketCommitChanges).toHaveBeenCalledWith('w1', 35, 'a41c9e2aaaa');
    expect(api.ticketCommitChanges).toHaveBeenCalledWith('w1', 35, '7f03b5dbbbb');
    expect(el.querySelectorAll('.files').length).toBe(2);
    const files = el.querySelector('.files')!.querySelectorAll<HTMLButtonElement>('.file');
    expect([...files].map((b) => b.querySelector('.path')!.textContent)).toEqual(['ui/src/app/git/git-pill.component.ts', 'logo.png']);
    expect(files[0].querySelector('.fstat')!.textContent).toBe('+1 −1');
    // Files start open on their diffs; a binary file says why it has none.
    expect(files[0].getAttribute('aria-expanded')).toBe('true');
    expect(el.querySelector('.diff .row.add .txt')!.textContent).toBe('three');
    expect(el.querySelector('.diff .row.del .txt')!.textContent).toBe('two');
    expect(el.textContent).toContain('Diff not shown');

    files[0].click();
    f.detectChanges();
    expect(files[0].getAttribute('aria-expanded')).toBe('false');
    expect(el.querySelector('.files')!.querySelector('.diff')).toBeNull();
  });

  it('closes a commit on click, keeps it closed across a refresh, and reopens it', async () => {
    const { f, el } = await setup();
    await flush(f);
    const toggle = el.querySelector('.c-toggle') as HTMLButtonElement;
    toggle.click();
    f.detectChanges();
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(el.querySelectorAll('.files').length).toBe(1);
    f.componentRef.setInput('version', 1);
    f.detectChanges();
    await flush(f);
    expect(el.querySelectorAll('.files').length).toBe(1);
    toggle.click();
    await flush(f);
    expect(el.querySelectorAll('.files').length).toBe(2);
  });

  it('shows a load error', async () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { ticketCommits: vi.fn(async () => { throw new Error('no repo'); }) } }] });
    const f = TestBed.createComponent(TicketCommitsComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.componentRef.setInput('ticketId', 1);
    f.detectChanges();
    await flush(f);
    expect((f.nativeElement as HTMLElement).querySelector('.error')!.textContent).toBe('no repo');
  });
});

describe('fileRows', () => {
  it('does not count a final newline as an extra line, like git', async () => {
    const { fileRows, rowStat } = await import('./file-rows');
    expect(rowStat(fileRows({ path: 'a', status: 'A', old: null, new: 'hello\nworld\n' }))).toEqual([2, 0]);
    expect(rowStat(fileRows({ path: 'a', status: 'D', old: 'x\ny\n', new: null }))).toEqual([0, 2]);
    expect(rowStat(fileRows({ path: 'a', status: 'M', old: 'one\ntwo\n', new: 'one\nthree\n' }))).toEqual([1, 1]);
  });
});
