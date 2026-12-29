import { ChangeDetectionStrategy, Component, computed, effect, input, output, signal } from '@angular/core';
import type { GitFileDiffDto } from '../api.service';
import { DiffRow, lineDiff } from '../diff';

/** Diff rows for an uncommitted file (a deleted file shows all its old lines). */
export function workingRows(d: GitFileDiffDto): DiffRow[] {
  if (d.binary || d.tooLarge) return [];
  if (d.newText === null) {
    if (d.oldText === null) return [];
    const lines = d.oldText.split('\n');
    if (lines.at(-1) === '') lines.pop();
    return lines.map((text, i) => ({ kind: 'del' as const, no: i + 1, text }));
  }
  // Like git, the final newline is not a line of its own.
  const eol = (t: string) => (t.endsWith('\n') ? t.slice(0, -1) : t);
  return lineDiff(d.oldText === null ? null : eol(d.oldText), eol(d.newText));
}

/** Rows shown before "Show all". */
const ROW_CAP = 600;

/** Old and new line numbers of a row (blank on the side it is not on). */
function nums(r: DiffRow): [string, string] {
  if (r.kind === 'gap') return ['', ''];
  const o = r.oldNo ?? (r.kind === 'add' ? 0 : r.no);
  const n = r.newNo ?? (r.kind === 'del' ? 0 : r.no);
  return [o ? String(o) : '', n ? String(n) : ''];
}

/**
 * One file's diff, wide: a header (‹ History, the path, +/−) over rows with
 * old and new line numbers. The Git screen shows it in place of the graph.
 */
@Component({
  selector: 'hmx-git-diff',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (header()) {
    <div class="dvh">
      <button type="button" class="back" title="Back to the history (Esc)" (click)="back.emit()">
        <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 3L4.5 6l3 3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>{{ backLabel() }}
      </button>
      <span class="path mono" [title]="path()"><bdi>{{ dir() }}<b>{{ name() }}</b></bdi></span>
      <span class="sp"></span>
      @if (rows()) {
        <span class="mono"><span [class.add]="stat()[0]" [class.z]="!stat()[0]">+{{ stat()[0] }}</span> <span [class.del]="stat()[1]" [class.z]="!stat()[1]">−{{ stat()[1] }}</span></span>
      }
      <span class="keys"><span class="kbd mono">↑↓</span> files</span>
    </div>
    }
    <div class="body mono" tabindex="0" aria-label="Diff">
      @if (note()) {
        <div class="note">{{ note() }}</div>
      } @else if (rows(); as rs) {
        @if (!rs.length) {
          <div class="note">No line changes.</div>
        }
        @for (r of shown(); track $index) {
          @if (r.kind === 'gap') {
            <div class="ln gap"><span></span><span></span><span></span><span>⋯</span></div>
          } @else {
            <div class="ln" [class.a]="r.kind === 'add'" [class.d]="r.kind === 'del'"><span>{{ num(r)[0] }}</span><span>{{ num(r)[1] }}</span><span>{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : '' }}</span><span>{{ r.text }}</span></div>
          }
        }
        @if (rs.length > cap && !full()) {
          <button type="button" class="more" (click)="full.set(true)">Show all {{ rs.length }} lines</button>
        }
      }
    </div>
  `,
  styles: `
    :host { display: flex; flex-direction: column; min-width: 0; min-height: 0; background: var(--pane-bg); }
    button { font: inherit; color: inherit; cursor: default; }
    :is(button, [tabindex]):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); }
    .add { color: var(--diff-add-fg); }
    .del { color: var(--diff-del-fg); }
    .z { color: var(--text-3); opacity: 0.6; }
    .sp { flex: 1; }
    .dvh { flex: none; display: flex; align-items: center; gap: 10px; height: 38px; padding: 0 14px 0 8px; border-bottom: 1px solid var(--hairline); color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; }
    .dvh .mono { font-size: calc(11.5px * var(--text-scale, 1)); }
    .back { display: inline-flex; align-items: center; gap: 4px; height: 24px; padding: 0 8px 0 4px; border: 0; border-radius: 6px; background: none; color: var(--text-2); }
    .back:hover { background: var(--hover-strong); color: var(--text); }
    .path { min-width: 0; overflow: hidden; text-overflow: ellipsis; direction: rtl; text-align: left; color: var(--text-2); }
    .path b { color: var(--text); font-weight: 500; }
    .kbd { padding: 0 5px; line-height: 16px; border-radius: 4px; border: 1px solid var(--border); font-size: calc(10.5px * var(--text-scale, 1)); }
    .body { flex: 1; min-height: 0; overflow: auto; padding: 6px 0 24px; outline: none; font-size: calc(12px * var(--text-scale, 1)); line-height: 20px; }
    .note { padding: 12px 16px; color: var(--text-3); font-family: var(--font-sans); }
    .ln { display: grid; grid-template-columns: 52px 52px 18px minmax(0, 1fr); padding-right: 16px; color: var(--text-2); }
    .ln span:nth-child(-n + 2) { padding-right: 10px; text-align: right; color: var(--text-3); user-select: none; }
    .ln span:nth-child(3) { color: var(--text-3); user-select: none; }
    .ln span:last-child { white-space: pre-wrap; overflow-wrap: anywhere; }
    .ln.a { background: color-mix(in srgb, var(--st-done) 10%, transparent); color: var(--text); }
    .ln.a span:nth-child(3) { color: var(--diff-add-fg); }
    .ln.d { background: color-mix(in srgb, var(--danger) 10%, transparent); }
    .ln.d span:nth-child(3) { color: var(--diff-del-fg); }
    .ln.gap { background: var(--hover); color: var(--text-3); }
    .more { display: block; margin: 6px 0 0 122px; padding: 2px 0; border: 0; background: none; color: var(--text-2); font-family: var(--font-sans); }
    .more:hover { color: var(--text); }
  `,
})
export class GitDiffComponent {
  readonly path = input.required<string>();
  /** The diff rows; null while loading or when there are none to show. */
  readonly rows = input<DiffRow[] | null>(null);
  /** Shown instead of rows: Loading…, Binary file., an error. */
  readonly note = input('');
  /** Where the back button goes. */
  readonly backLabel = input('History');
  readonly back = output<void>();
  /** The History/path/+− header; off when the host draws its own. */
  readonly header = input(true);

  protected readonly cap = ROW_CAP;
  protected readonly full = signal(false);
  protected readonly dir = computed(() => this.path().slice(0, this.path().lastIndexOf('/') + 1));
  protected readonly name = computed(() => this.path().slice(this.path().lastIndexOf('/') + 1));
  protected readonly shown = computed(() => {
    const rs = this.rows() ?? [];
    return this.full() ? rs : rs.slice(0, ROW_CAP);
  });
  protected readonly stat = computed(() => {
    let a = 0, d = 0;
    for (const r of this.rows() ?? []) {
      if (r.kind === 'add') a++;
      else if (r.kind === 'del') d++;
    }
    return [a, d] as const;
  });

  constructor() {
    // A new file starts capped again.
    effect(() => {
      this.path();
      this.full.set(false);
    });
  }

  protected num(r: DiffRow): [string, string] {
    return nums(r);
  }
}
