import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';

/** One changed file as the Git screen lists it. */
export interface ListFile {
  path: string;
  /** M, A, D, R or ! (conflicted). */
  status: string;
  added: number | null;
  removed: number | null;
  /** Hover title for the status letter. */
  hint?: string;
}

export interface FileGroup {
  dir: string;
  /** `fdir`: the file's folder, shown after its name in a flat list. */
  files: (ListFile & { name: string; fdir?: string })[];
}

/** One group of every file, by path, each naming its folder (the narrow Git pane). */
export function flatGroup(files: ListFile[]): FileGroup[] {
  if (!files.length) return [];
  const rows = files.map((f) => {
    const i = f.path.lastIndexOf('/');
    return { ...f, name: f.path.slice(i + 1), fdir: i < 0 ? '' : f.path.slice(0, i) };
  });
  return [{ dir: '', files: rows.sort((a, b) => a.path.localeCompare(b.path)) }];
}

/** Files grouped by folder: root files first, then folders A→Z, names A→Z inside. */
export function groupByDir(files: ListFile[]): FileGroup[] {
  const by = new Map<string, FileGroup['files']>();
  for (const f of files) {
    const i = f.path.lastIndexOf('/');
    const dir = i < 0 ? '' : f.path.slice(0, i + 1);
    if (!by.has(dir)) by.set(dir, []);
    by.get(dir)!.push({ ...f, name: f.path.slice(i + 1) });
  }
  return [...by.entries()]
    .sort(([a], [b]) => (a === '' ? -1 : b === '' ? 1 : a.localeCompare(b)))
    .map(([dir, fs]) => ({ dir, files: fs.sort((a, b) => a.name.localeCompare(b.name)) }));
}

/** Paths in the order the list shows them (for ↑↓). */
export function listOrder(files: ListFile[]): string[] {
  return groupByDir(files).flatMap((g) => g.files.map((f) => f.path));
}

/**
 * Changed files grouped by folder: status letter, name, +/−. A click asks to
 * open the file's diff. With `checks`, each file, folder and the whole list
 * get a checkbox (the uncommitted changes). `flat` lists them by path instead,
 * each with its folder after the name.
 */
@Component({
  selector: 'hmx-git-files',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="sum">
      @if (checks()) {
        <label class="hmx-check"><input type="checkbox" class="all" [attr.aria-label]="'Select all ' + label().toLowerCase()" [checked]="state(allPaths()) === 'all'" [indeterminate]="state(allPaths()) === 'some'" (change)="toggle.emit({ paths: allPaths(), on: $any($event.target).checked })" /><span aria-hidden="true"><svg class="on" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7"/></svg><svg class="mid" viewBox="0 0 12 12"><path d="M3 6h6"/></svg></span></label>
      }
      <span>{{ label() }}</span><span class="mono dim">{{ files().length }}</span>
      <span class="sp"></span>
      <span class="mono"><span [class.add]="sum().added" [class.z]="!sum().added">+{{ sum().added }}</span> <span [class.del]="sum().removed" [class.z]="!sum().removed">−{{ sum().removed }}</span></span>
    </div>
    @for (g of groups(); track g.dir) {
      @if (g.dir) {
        <div class="dir mono" [title]="g.dir">
          @if (checks()) {
            <label class="hmx-check"><input type="checkbox" class="dbox" [attr.aria-label]="'Select ' + g.dir" [checked]="state(paths(g)) === 'all'" [indeterminate]="state(paths(g)) === 'some'" (change)="toggle.emit({ paths: paths(g), on: $any($event.target).checked })" /><span aria-hidden="true"><svg class="on" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7"/></svg><svg class="mid" viewBox="0 0 12 12"><path d="M3 6h6"/></svg></span></label>
          }
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M1.5 3.2c0-.5.4-.9.9-.9h2.4l1 1.1h3.8c.5 0 .9.4.9.9v4.9c0 .5-.4.9-.9.9H2.4c-.5 0-.9-.4-.9-.9z" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>
          <span class="dn"><bdi>{{ g.dir }}</bdi></span>
        </div>
      }
      @for (f of g.files; track f.path) {
        <div class="file" [class.sel]="selected() === f.path" [class.top]="!g.dir">
          @if (checks(); as c) {
            <label class="hmx-check"><input type="checkbox" class="fbox" [checked]="c.has(f.path)" [attr.aria-label]="'Include ' + f.path" (change)="toggle.emit({ paths: [f.path], on: $any($event.target).checked })" /><span aria-hidden="true"><svg class="on" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7"/></svg><svg class="mid" viewBox="0 0 12 12"><path d="M3 6h6"/></svg></span></label>
          }
          <button type="button" class="fbtn" [attr.data-path]="f.path" [attr.aria-current]="selected() === f.path" [title]="f.path" (click)="open.emit(f.path)">
            <span [class]="'st mono s' + f.status" [title]="f.hint ?? ''">{{ f.status }}</span>
            <span class="nm">{{ f.name }}</span>
            @if (f.fdir) {
              <span class="fd"><bdi>{{ f.fdir }}</bdi></span>
            }
            <span class="sp"></span>
            @if (f.added !== null && f.removed !== null) {
              <span class="mono"><span [class.add]="f.added" [class.z]="!f.added">+{{ f.added }}</span> <span [class.del]="f.removed" [class.z]="!f.removed">−{{ f.removed }}</span></span>
            }
          </button>
        </div>
      }
    }
  `,
  styles: `
    :host { display: block; padding: 8px; font-size: calc(12px * var(--text-scale, 1)); }
    button, input { font: inherit; color: inherit; }
    button { cursor: default; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); font-size: calc(11px * var(--text-scale, 1)); }
    .dim, .z { color: var(--text-3); }
    .z { opacity: 0.6; }
    .add { color: var(--diff-add-fg); }
    .del { color: var(--diff-del-fg); }
    .sp { flex: 1; }
    .sum { display: flex; align-items: center; gap: 8px; min-height: 26px; padding: 0 8px; color: var(--text-2); font-weight: 500; }
    .sum .mono { font-weight: 400; }
    .dir { display: flex; align-items: center; gap: 6px; min-height: 24px; margin-top: 4px; padding: 0 8px; color: var(--text-3); white-space: nowrap; overflow: hidden; }
    .dn { min-width: 0; overflow: hidden; text-overflow: ellipsis; direction: rtl; text-align: left; }
    .file { display: flex; align-items: center; gap: 8px; min-height: 26px; padding: 0 8px 0 20px; border-radius: 6px; color: var(--text-2); }
    .file.top { padding-left: 8px; }
    .file:hover { background: var(--hover-strong); }
    .file.sel { background: var(--selected); color: var(--text); }
    .fbtn { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 26px; padding: 0; border: 0; background: none; text-align: left; white-space: nowrap; }
    .st { flex: none; width: 12px; text-align: center; color: var(--text-3); }
    .sA { color: var(--diff-add-fg); }
    .sD, .s\\! { color: var(--diff-del-fg); }
    .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .fd { flex: 0 9999 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; direction: rtl; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
  `,
})
export class GitFilesComponent {
  readonly files = input.required<ListFile[]>();
  /** The file whose diff is open. */
  readonly selected = input<string | null>(null);
  /** Checked paths; null = no checkboxes. */
  readonly checks = input<ReadonlySet<string> | null>(null);
  readonly label = input('Files');
  /** By path, folder after the name, instead of grouped by folder. */
  readonly flat = input(false);
  readonly open = output<string>();
  readonly toggle = output<{ paths: string[]; on: boolean }>();

  protected readonly groups = computed(() => (this.flat() ? flatGroup(this.files()) : groupByDir(this.files())));
  protected readonly allPaths = computed(() => this.files().map((f) => f.path));
  protected readonly sum = computed(() => this.files().reduce((t, f) => ({ added: t.added + (f.added ?? 0), removed: t.removed + (f.removed ?? 0) }), { added: 0, removed: 0 }));

  protected paths(g: FileGroup): string[] {
    return g.files.map((f) => f.path);
  }

  protected state(paths: string[]): 'all' | 'some' | 'none' {
    const c = this.checks();
    const n = c ? paths.filter((p) => c.has(p)).length : 0;
    return n === 0 ? 'none' : n === paths.length ? 'all' : 'some';
  }
}
