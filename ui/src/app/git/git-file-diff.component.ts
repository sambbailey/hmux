import { ChangeDetectionStrategy, Component, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitFileDto } from '../api.service';
import type { DiffRow } from '../diff';
import { GitDiffComponent, workingRows } from './git-diff.component';
import { GitViewService } from './git-view.service';

/** The Git pane's files in the order it lists them: Tracked by path, then Untracked by path. */
export function paneOrder(files: GitFileDto[]): string[] {
  const by = (fs: GitFileDto[]) => fs.map((f) => f.path).sort((a, b) => a.localeCompare(b));
  return [...by(files.filter((f) => f.tracked)), ...by(files.filter((f) => !f.tracked))];
}

/**
 * An uncommitted file's diff over the tabs, opened from the Git side pane.
 * Back or Esc returns to the tabs; ↑↓ step through the pane's files.
 */
@Component({
  selector: 'hmx-git-file-diff',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GitDiffComponent],
  host: { '(document:keydown)': 'onKey($event)' },
  template: `
    <div class="fh">
      @if (letter(); as l) {
        <span [class]="'st mono s' + l" aria-hidden="true">{{ l }}</span>
      }
      <span class="nm">{{ name() }}</span>
      @if (dir()) {
        <span class="dir">{{ dir() }}</span>
      }
      <span class="sp"></span>
      @if (rows()) {
        <span class="mono"><span [class.add]="stat()[0]" [class.z]="!stat()[0]">+{{ stat()[0] }}</span> <span [class.del]="stat()[1]" [class.z]="!stat()[1]">−{{ stat()[1] }}</span></span>
      }
      <button type="button" class="x" aria-label="Close diff (Esc)" (click)="back.emit()">
        <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
      </button>
    </div>
    <hmx-git-diff [path]="path()" [rows]="rows()" [note]="note()" [header]="false" />
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 21; display: flex; flex-direction: column; background: var(--pane-bg); }
    hmx-git-diff { flex: 1; }
    .fh { flex: none; display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 8px 0 16px; border-bottom: 1px solid var(--hairline); white-space: nowrap; font-size: calc(12.5px * var(--text-scale, 1)); }
    .mono { font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); }
    .st { flex: none; color: var(--text-3); }
    .sA { color: var(--diff-add-fg); }
    .sD, .s\\! { color: var(--diff-del-fg); }
    .nm { flex: none; color: var(--text); font-weight: 500; }
    .dir { min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .sp { flex: 1; }
    .add { color: var(--diff-add-fg); }
    .del { color: var(--diff-del-fg); }
    .z { color: var(--text-3); opacity: 0.6; }
    .x { flex: none; display: grid; place-items: center; width: 26px; height: 26px; margin-left: 4px; padding: 0; border: 0; border-radius: 6px; background: none; color: var(--text-3); cursor: default; }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    .x:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  `,
})
export class GitFileDiffComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  readonly path = input.required<string>();
  readonly back = output<void>();
  /** ↑↓: show this file instead. */
  readonly step = output<string>();

  private readonly api = inject(HmuxApi);
  private readonly svc = inject(GitViewService);
  protected readonly rows = signal<DiffRow[] | null>(null);
  protected readonly note = signal('');
  protected readonly name = computed(() => this.path().slice(this.path().lastIndexOf('/') + 1));
  protected readonly dir = computed(() => this.path().slice(0, Math.max(0, this.path().lastIndexOf('/'))));
  /** M, A, D, R or ! from the pane's status; untracked reads as A. */
  protected readonly letter = computed(() => {
    const f = this.svc.cachedStatus(this.workspaceId())?.files.find((x) => x.path === this.path());
    return f ? ({ modified: 'M', added: 'A', deleted: 'D', renamed: 'R', untracked: 'A', conflicted: '!' } as const)[f.status] : '';
  });
  protected readonly stat = computed(() => {
    let a = 0;
    let d = 0;
    for (const r of this.rows() ?? []) {
      if (r.kind === 'add') a++;
      else if (r.kind === 'del') d++;
    }
    return [a, d] as const;
  });
  private seq = 0;
  private alive = true;
  private shown = '';

  constructor() {
    // Load on open, on a new file, and again after a commit, fetch or switch.
    effect(() => {
      const ws = this.workspaceId();
      const path = this.path();
      this.svc.tick();
      untracked(() => this.load(ws, path));
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
  }

  private load(ws: string, path: string): void {
    const seq = ++this.seq;
    if (path !== this.shown) {
      this.shown = path;
      this.rows.set(null);
      this.note.set('');
    }
    this.api.gitFileDiff(ws, path).then(
      (d) => {
        if (!this.alive || seq !== this.seq) return;
        this.note.set(d.binary ? 'Binary file.' : d.tooLarge ? 'Too large to show.' : '');
        this.rows.set(workingRows(d));
      },
      (e: unknown) => {
        if (this.alive && seq === this.seq) this.note.set(e instanceof Error ? e.message : String(e));
      },
    );
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest?.('input, textarea, select, [contenteditable], .xterm, .hmx-pop')) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      this.back.emit();
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const list = paneOrder(this.svc.cachedStatus(this.workspaceId())?.files ?? []);
    const i = list.indexOf(this.path());
    const next = list[Math.max(0, Math.min(list.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    e.preventDefault();
    if (next && next !== this.path()) this.step.emit(next);
  }
}
