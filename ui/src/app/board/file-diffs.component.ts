import { ChangeDetectionStrategy, Component, computed, input, signal } from '@angular/core';
import { FileView, rowStat } from './file-rows';

/** Diff rows shown per file before "Show all". */
const ROW_CAP = 80;

/**
 * Changed files as an inset list: each a row (chevron, path trimmed from the
 * left, +/−) that opens on its diff. Files start open; long diffs stop at
 * {@link ROW_CAP} rows until "Show all".
 */
@Component({
  selector: 'hmx-file-diffs',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @for (f of rows(); track f.path) {
      <button type="button" class="file mono" [class.on]="!closed().has(f.path)" [attr.aria-expanded]="!closed().has(f.path)" (click)="toggle(f.path)">
        <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M2.5 1.5L5.5 4 2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>
        <span class="st">{{ f.status }}</span>
        <span class="path" [title]="f.path"><bdi>{{ f.path }}</bdi></span>
        <span class="fstat">+{{ f.stat[0] }} −{{ f.stat[1] }}</span>
      </button>
      @if (!closed().has(f.path)) {
        @if (f.rows; as rows) {
          @if (rows.length) {
            <div class="diff mono">
              @for (r of shown(rows, f.path); track $index) {
                @if (r.kind === 'gap') {
                  <div class="row gap">⋯</div>
                } @else {
                  <div class="row" [class.add]="r.kind === 'add'" [class.del]="r.kind === 'del'">
                    <span class="no">{{ r.no }}</span><span class="sign">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span><span class="txt">{{ r.text }}</span>
                  </div>
                }
              }
              @if (rows.length > cap && !full().has(f.path)) {
                <button type="button" class="more" (click)="showAll(f.path)">Show all {{ rows.length }} lines</button>
              }
            </div>
          } @else {
            <div class="muted pad">No line changes.</div>
          }
        } @else {
          <div class="muted pad">Diff not shown (binary or too large).</div>
        }
      }
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; padding: 4px; border-radius: 8px; background: var(--hover); }
    button { font: inherit; color: inherit; cursor: default; text-align: left; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--font-mono); }
    .muted { color: var(--text-3); }
    .pad { padding: 6px 8px; }
    .file { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .file:hover, .file.on { background: var(--selected); color: var(--text); }
    .chev { flex: none; transition: transform 120ms var(--ease); }
    .file.on .chev { transform: rotate(90deg); }
    .st { flex: none; width: 1ch; color: var(--text-3); }
    /* Trim long paths from the left so the file name stays visible. */
    .path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left; }
    .fstat { flex: none; color: var(--text-3); }
    .diff { margin: 2px 0 6px; padding: 4px 0; border-radius: 6px; background: var(--pane-bg); font-size: calc(11px * var(--text-scale, 1)); line-height: 1.6; }
    .row { display: grid; grid-template-columns: 3em 1.3em minmax(0, 1fr); padding-right: 8px; color: var(--text-2); }
    .row.add { background: color-mix(in srgb, var(--st-done) 10%, transparent); color: var(--text); }
    .row.del { background: color-mix(in srgb, var(--danger) 10%, transparent); }
    .row.gap { display: block; padding-left: 4.3em; color: var(--text-3); }
    .no { padding-right: 8px; text-align: right; color: var(--text-3); }
    .txt { white-space: pre-wrap; overflow-wrap: anywhere; }
    .more { display: block; margin: 4px 0 0 4.3em; padding: 2px 0; border: 0; background: none; color: var(--text-2); font-family: inherit; font-size: calc(11.5px * var(--text-scale, 1)); }
    .more:hover { color: var(--text); }
  `,
})
export class FileDiffsComponent {
  readonly files = input.required<FileView[]>();

  protected readonly rows = computed(() => this.files().map((f) => ({ ...f, stat: rowStat(f.rows) })));
  /** Files start open; these are the ones the owner closed. */
  protected readonly closed = signal<ReadonlySet<string>>(new Set());
  /** Files showing every row, past the cap. */
  protected readonly full = signal<ReadonlySet<string>>(new Set());
  protected readonly cap = ROW_CAP;

  protected shown<T>(rows: T[], path: string): T[] {
    return this.full().has(path) ? rows : rows.slice(0, ROW_CAP);
  }

  protected showAll(path: string): void {
    this.full.update((s) => new Set(s).add(path));
  }

  protected toggle(path: string): void {
    this.closed.update((s) => {
      const next = new Set(s);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  }
}
