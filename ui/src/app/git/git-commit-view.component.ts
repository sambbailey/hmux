import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type FileChangeDto, type GitCommitDto } from '../api.service';
import type { DiffRow } from '../diff';
import { ago } from '../notifications.service';
import { GitDiffComponent, workingRows } from './git-diff.component';
import { initials } from './git-pane.component';

/** One file of the commit, with its rows and +/− worked out once. */
export interface CommitFile {
  path: string;
  name: string;
  dir: string;
  /** A, M, D or R. */
  status: string;
  rows: DiffRow[];
  added: number;
  removed: number;
  /** Shown instead of rows: a binary file, or no line changes. */
  note: string;
}

export function commitFile(f: FileChangeDto): CommitFile {
  const i = f.path.lastIndexOf('/');
  const binary = f.old === null && f.new === null && f.status !== 'D';
  const rows = binary ? [] : workingRows({ oldText: f.old, newText: f.new, binary: false, tooLarge: false });
  let added = 0;
  let removed = 0;
  for (const r of rows) {
    if (r.kind === 'add') added++;
    else if (r.kind === 'del') removed++;
  }
  return {
    path: f.path,
    name: f.path.slice(i + 1),
    dir: i < 0 ? '' : f.path.slice(0, i),
    status: f.status.charAt(0) || 'M',
    rows,
    added,
    removed,
    note: binary ? 'Binary file.' : rows.length ? '' : 'No line changes.',
  };
}

/**
 * A whole commit over the tabs, opened from the Git pane's History: the author,
 * date and subject, the short hash (click to copy) and totals, then one folding
 * section per file with its diff. The first file starts open. ↑↓ step through the
 * files (opening the one reached), Esc or × closes.
 */
@Component({
  selector: 'hmx-git-commit-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GitDiffComponent],
  host: { '(document:keydown)': 'onKey($event)' },
  template: `
    <div class="ch">
      <span class="av" aria-hidden="true">{{ initials(commit().author) }}</span>
      <div class="meta">
        <div class="who"><span class="au">{{ commit().author }}</span><span>{{ when() }}</span></div>
        <div class="subj">{{ commit().subject }}</div>
      </div>
      <div class="acts">
        <button type="button" class="sha mono" [attr.aria-label]="'Copy commit hash ' + commit().short" (click)="copy()">
          <svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true"><rect x="4" y="4" width="6" height="6" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M2.5 7.5v-5h5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>
          {{ copied() ? 'Copied' : commit().short }}
        </button>
        @if (files(); as fs) {
          <span class="cnt">{{ fs.length }} {{ fs.length === 1 ? 'file' : 'files' }}</span>
          <span class="mono"><span class="add">+{{ totals()[0] }}</span> <span class="del">−{{ totals()[1] }}</span></span>
        }
        <button type="button" class="x" aria-label="Close commit (Esc)" (click)="closed.emit()">
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
        </button>
      </div>
    </div>
    <div class="files">
      @if (error(); as e) {
        <div class="note err">{{ e }}</div>
      } @else if (!files()) {
        <div class="note">Loading…</div>
      }
      @for (f of files() ?? []; track f.path; let i = $index) {
        <section class="sec">
          <button type="button" class="fh" [class.cur]="i === current()" [attr.aria-expanded]="open().has(f.path)" [attr.data-path]="f.path" (click)="toggle(f.path, i)">
            <svg class="chev" [class.on]="open().has(f.path)" width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3l3 3-3 3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
            <span [class]="'st mono s' + f.status" aria-hidden="true">{{ f.status }}</span>
            <span class="nm">{{ f.name }}</span>
            @if (f.dir) {
              <span class="dir">{{ f.dir }}</span>
            }
            <span class="sp"></span>
            <span class="mono"><span [class.add]="f.added" [class.z]="!f.added">+{{ f.added }}</span> <span [class.del]="f.removed" [class.z]="!f.removed">−{{ f.removed }}</span></span>
          </button>
          @if (open().has(f.path)) {
            <hmx-git-diff [path]="f.path" [rows]="f.rows" [note]="f.note" [header]="false" />
          }
        </section>
      }
    </div>
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 21; display: flex; flex-direction: column; background: var(--pane-bg); font-size: calc(12.5px * var(--text-scale, 1)); }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); }
    .add { color: var(--diff-add-fg); }
    .del { color: var(--diff-del-fg); }
    .z { color: var(--text-3); opacity: 0.6; }
    .sp { flex: 1; }
    .ch { flex: none; display: flex; align-items: flex-start; gap: 14px; padding: 16px 12px 14px 16px; border-bottom: 1px solid var(--hairline); }
    .av { flex: none; width: 32px; height: 32px; border-radius: 50%; display: grid; place-items: center; background: var(--surface); box-shadow: inset 0 0 0 1px var(--border); color: var(--text-2); font-size: 12px; font-weight: 600; }
    .meta { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 6px; }
    .who { display: flex; align-items: baseline; gap: 8px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .au { color: var(--text); font-weight: 500; font-size: calc(13px * var(--text-scale, 1)); }
    .subj { color: var(--text); font-weight: 500; font-size: calc(14px * var(--text-scale, 1)); line-height: 1.4; overflow-wrap: anywhere; }
    .acts { flex: none; display: flex; align-items: center; gap: 8px; }
    .sha { display: flex; align-items: center; gap: 6px; height: 26px; padding: 0 8px; border: 0; border-radius: 6px; box-shadow: inset 0 0 0 1px var(--border); background: transparent; color: var(--text-2); }
    .sha:hover { background: var(--hover-strong); color: var(--text); }
    .cnt { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .x { display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: none; color: var(--text-3); }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    .files { flex: 1; min-height: 0; overflow: auto; }
    .note { padding: 16px; color: var(--text-3); }
    .note.err { color: var(--danger); }
    .fh { position: sticky; top: 0; z-index: 1; width: 100%; display: flex; align-items: center; gap: 8px; height: 36px; padding: 0 16px; border: 0; border-bottom: 1px solid var(--hairline); background: var(--sidebar-bg); text-align: left; white-space: nowrap; }
    .fh:hover, .fh.cur { background: var(--hover); }
    .sec + .sec .fh { border-top: 1px solid var(--hairline); }
    .chev { flex: none; color: var(--text-3); transition: transform 120ms var(--ease); }
    .chev.on { transform: rotate(90deg); }
    @media (prefers-reduced-motion: reduce) { .chev { transition: none; } }
    .st { flex: none; color: var(--text-3); }
    .sA { color: var(--diff-add-fg); }
    .sD { color: var(--diff-del-fg); }
    .nm { flex: none; color: var(--text); font-weight: 500; }
    .dir { min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
  `,
})
export class GitCommitViewComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  readonly commit = input.required<GitCommitDto>();
  readonly closed = output<void>();

  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly files = signal<CommitFile[] | null>(null);
  protected readonly error = signal('');
  /** Unfolded files. */
  protected readonly open = signal<ReadonlySet<string>>(new Set());
  /** The file ↑↓ last reached (or the one last clicked). */
  protected readonly current = signal(0);
  protected readonly copied = signal(false);
  protected readonly initials = initials;
  protected readonly totals = computed(() => (this.files() ?? []).reduce((t, f) => [t[0] + f.added, t[1] + f.removed] as [number, number], [0, 0] as [number, number]));
  protected readonly when = computed(() => {
    const d = new Date(this.commit().timeSecs * 1000);
    const s = ago(d.getTime(), Date.now());
    const date = d.toLocaleString(undefined, { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });
    return `${date} · ${s === 'now' ? 'just now' : s + ' ago'}`;
  });
  private alive = true;
  private seq = 0;
  private copyTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    effect(() => {
      const ws = this.workspaceId();
      const hash = this.commit().hash;
      untracked(() => this.load(ws, hash));
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
    clearTimeout(this.copyTimer);
  }

  private load(ws: string, hash: string): void {
    const seq = ++this.seq;
    this.files.set(null);
    this.error.set('');
    this.api.gitCommitFiles(ws, hash).then(
      (fs) => {
        if (!this.alive || seq !== this.seq) return;
        const files = fs.map(commitFile);
        this.files.set(files);
        this.current.set(0);
        this.open.set(new Set(files.length ? [files[0].path] : []));
      },
      (e: unknown) => {
        if (this.alive && seq === this.seq) this.error.set(e instanceof Error ? e.message : String(e));
      },
    );
  }

  protected toggle(path: string, i: number): void {
    this.current.set(i);
    this.open.update((s) => {
      const n = new Set(s);
      if (n.has(path)) n.delete(path);
      else n.add(path);
      return n;
    });
  }

  protected copy(): void {
    void navigator.clipboard?.writeText(this.commit().hash).then(() => {
      if (!this.alive) return;
      this.copied.set(true);
      clearTimeout(this.copyTimer);
      this.copyTimer = setTimeout(() => this.copied.set(false), 1200);
    });
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest?.('input, textarea, select, [contenteditable], .xterm, .hmx-pop')) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      this.closed.emit();
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const fs = this.files();
    if (!fs?.length) return;
    e.preventDefault();
    const i = Math.max(0, Math.min(fs.length - 1, this.current() + (e.key === 'ArrowDown' ? 1 : -1)));
    this.current.set(i);
    const path = fs[i].path;
    this.open.update((s) => (s.has(path) ? s : new Set([...s, path])));
    queueMicrotask(() => this.host.nativeElement.querySelector<HTMLElement>(`.fh[data-path="${CSS.escape(path)}"]`)?.scrollIntoView?.({ block: 'start' }));
  }
}
