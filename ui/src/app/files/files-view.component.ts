import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  Injector,
  OnDestroy,
  afterNextRender,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import { HmuxApi, type FileEntryDto, type GitFileStatus } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { FilesViewService, type FilesSession, type OpenFile } from './files-view.service';

type Cm = typeof import('./cm');

const WIDTH_KEY = 'hmux.files.treeWidth';

/** Per-project tabs and tree, kept while the app runs (this module loads with the view, so it lives here). */
const sessions = new Map<string, FilesSession>();
function sessionFor(ws: string): FilesSession {
  let s = sessions.get(ws);
  if (!s)
    sessions.set(
      ws,
      (s = { open: [], active: null, expanded: new Set(), children: new Map(), git: new Map() }),
    );
  return s;
}

/** How often the open file and git status are checked for changes on disk. */
const POLL_MS = 2000;

interface Row {
  path: string;
  name: string;
  depth: number;
  dir: boolean;
  ignored: boolean;
  open: boolean;
  /** The name as shown: a folded chain reads `.github / workflows`. */
  label: string;
  /** Dotfiles are dimmed, like ignored ones. */
  dot: boolean;
  /** Shown after the name while filtering: the folder it is in. */
  where: string | null;
}

/** Name colour by git state: m(odified), a(dded/untracked), d(eleted/conflicted). */
const GIT: Record<GitFileStatus, string> = {
  modified: 'm',
  renamed: 'm',
  added: 'a',
  untracked: 'a',
  deleted: 'd',
  conflicted: 'd',
};

const join = (dir: string, name: string) => (dir ? dir + '/' + name : name);
const baseName = (p: string) => p.slice(p.lastIndexOf('/') + 1);

/**
 * The Files view: the project's folder as a tree on the left, open files as
 * tabs with a CodeMirror editor on the right. ⌘S saves; a save never
 * overwrites a change an agent made on disk meanwhile (a banner offers to
 * reload theirs or keep yours). Replaces the tab area while open, like Git.
 */
@Component({
  selector: 'hmx-files-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ConfirmDialogComponent],
  host: { tabindex: '-1', '[style.grid-template-columns]': 'treeWidth() + "px minmax(0, 1fr)"' },
  template: `
    <aside class="side" aria-label="Files">
      <div class="head">
        <span class="root" [title]="workspaceName()"
          ><svg
            class="ic"
            width="15"
            height="15"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.3"
            stroke-linejoin="round"
            stroke-linecap="round"
            aria-hidden="true"
          >
            <path d="M2 12V4.5a1 1 0 0 1 1-1h3.5L8 5h4a1 1 0 0 1 1 1v1.2" />
            <path
              d="M2 12l1.5-4a1 1 0 0 1 .95-.65h9.3a.6.6 0 0 1 .56.8L12.9 12.3a1 1 0 0 1-.94.7H3a1 1 0 0 1-1-1Z"
            /></svg
          ><span class="rname">{{ workspaceName() }}</span></span
        >
        <button
          type="button"
          class="ibtn"
          [class.on]="searching()"
          title="Filter files"
          aria-label="Filter files"
          [attr.aria-pressed]="searching()"
          (click)="toggleSearch()"
        >
          <svg
            width="13"
            height="13"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            aria-hidden="true"
          >
            <circle cx="11" cy="11" r="7"></circle>
            <path d="m20 20-3.5-3.5"></path>
          </svg>
        </button>
        <button
          type="button"
          class="ibtn"
          title="Refresh"
          aria-label="Refresh files"
          (click)="reloadTree()"
        >
          <svg
            width="13"
            height="13"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            aria-hidden="true"
          >
            <path d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 2.5v3h-3" />
          </svg>
        </button>
      </div>
      @if (searching()) {
        <input
          #filterInput
          class="filter"
          aria-label="Filter loaded files"
          placeholder="Filter files"
          [value]="query()"
          (input)="query.set(filterInput.value)"
          (keydown.escape)="closeSearch($event)"
        />
      }
      <div class="tree" role="tree" aria-label="Workspace files">
        @for (r of rows(); track r.path) {
          <button
            type="button"
            class="row"
            role="treeitem"
            [class.sel]="r.path === active()"
            [class.dim]="r.ignored || r.dot"
            [attr.data-git]="gitState(r.path)"
            [attr.aria-expanded]="r.dir ? r.open : null"
            [attr.aria-selected]="r.path === active()"
            [title]="r.path"
            (click)="r.dir ? toggleDir(r.path) : openFile(r.path)"
          >
            <span class="ind" [style.width.px]="(r.depth + 1) * 16" aria-hidden="true"></span>
            @if (r.dir) {
              @if (r.open) {
                <svg
                  class="ic"
                  width="15"
                  height="15"
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.3"
                  stroke-linejoin="round"
                  stroke-linecap="round"
                  aria-hidden="true"
                >
                  <path d="M2 12V4.5a1 1 0 0 1 1-1h3.5L8 5h4a1 1 0 0 1 1 1v1.2" />
                  <path
                    d="M2 12l1.5-4a1 1 0 0 1 .95-.65h9.3a.6.6 0 0 1 .56.8L12.9 12.3a1 1 0 0 1-.94.7H3a1 1 0 0 1-1-1Z"
                  />
                </svg>
              } @else {
                <svg
                  class="ic"
                  width="15"
                  height="15"
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.3"
                  stroke-linejoin="round"
                  stroke-linecap="round"
                  aria-hidden="true"
                >
                  <path
                    d="M2 4.5V12a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1H8L6.5 3.5H3a1 1 0 0 0-1 1Z"
                  />
                </svg>
              }
            } @else {
              <svg
                class="ic"
                width="15"
                height="15"
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linejoin="round"
                stroke-linecap="round"
                aria-hidden="true"
              >
                <path d="M4 1.5h5l3.5 3.5v9.5h-8.5z" />
                <path d="M9 1.5V5h3.5" />
              </svg>
            }
            <span class="name">{{ r.label }}</span>
            @if (r.where) {
              <span class="where">{{ r.where }}</span>
            }
          </button>
        } @empty {
          <div class="empty">
            {{ treeError() ?? (query() ? 'No loaded file matches.' : 'Loading…') }}
          </div>
        }
      </div>
    </aside>
    <div
      class="split"
      [class.dragging]="dragging()"
      [style.left.px]="treeWidth() - 3"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize file tree"
      tabindex="0"
      [attr.aria-valuenow]="treeWidth()"
      [attr.aria-valuemin]="MIN_W"
      [attr.aria-valuemax]="MAX_W"
      title="Drag to resize · double-click to reset"
      (pointerdown)="startResize($event)"
      (dblclick)="setWidth(DEFAULT_W)"
      (keydown.arrowleft)="setWidth(treeWidth() - 16)"
      (keydown.arrowright)="setWidth(treeWidth() + 16)"
    ></div>
    <main class="main">
      <div class="tabs" role="tablist" aria-label="Open files">
        @for (f of openFiles(); track f.path) {
          <div class="ftab mono" [class.sel]="f.path === active()" [title]="f.path">
            <button
              type="button"
              role="tab"
              class="flabel"
              [attr.aria-selected]="f.path === active()"
              (click)="activate(f.path)"
            >
              {{ base(f.path) }}
            </button>
            <button
              type="button"
              class="fclose"
              [class.dirty]="isDirty(f)"
              [attr.aria-label]="'Close ' + base(f.path)"
              (click)="requestClose(f)"
            >
              <span class="x" aria-hidden="true">×</span
              ><span class="dot" aria-hidden="true"></span>
            </button>
          </div>
        }
        <span class="grow"></span>
        <button
          type="button"
          class="ibtn"
          title="Close Files (Esc)"
          aria-label="Close Files"
          (click)="closed.emit()"
        >
          ×
        </button>
      </div>
      @if (current(); as f) {
        @if (f.conflict) {
          <div class="banner" role="status">
            <span class="ndot" aria-hidden="true"></span>
            <span class="btext">This file changed on disk while you had unsaved edits.</span>
            <button type="button" class="bbtn" (click)="reloadTheirs(f)">Reload theirs</button>
            <button type="button" class="bbtn quiet" (click)="keepMine(f)">Keep mine</button>
          </div>
        }
        @if (f.note) {
          <div class="empty">{{ f.note }}</div>
        }
      } @else {
        <div class="empty center">Pick a file on the left to open it.</div>
      }
      <div #host class="editor" [hidden]="!current()?.state"></div>
      @if (current(); as f) {
        <footer class="foot mono">
          <span class="path">{{ f.path }}</span>
          @if (saveError(); as e) {
            <span class="err">{{ e }}</span>
          }
          <span class="grow"></span>
          @if (f.state) {
            <span>{{ cursor() }}</span>
            <span>{{ langName() }}</span>
            <span class="savest">{{ isDirty(f) ? 'Unsaved · ⌘S' : 'Saved' }}</span>
          }
        </footer>
      }
    </main>
    @if (closing(); as c) {
      <hmx-confirm-dialog
        [title]="'Close ' + base(c.path) + ' without saving?'"
        body="Your unsaved edits will be lost."
        confirmLabel="Close without saving"
        [danger]="true"
        (confirmed)="closeFile(c.path)"
        (cancelled)="closing.set(null)"
      />
    }
  `,
  styles: `
    :host {
      position: absolute;
      inset: 0;
      z-index: 21;
      display: grid;
      grid-template-columns: 264px minmax(0, 1fr);
      background: var(--pane-bg);
      outline: none;
    }
    button {
      font: inherit;
      color: inherit;
      cursor: default;
    }
    :is(button, input):focus-visible {
      outline: 2px solid var(--accent);
      outline-offset: -2px;
    }
    .split {
      position: absolute;
      top: 0;
      bottom: 0;
      width: 6px;
      z-index: 2;
      cursor: col-resize;
      touch-action: none;
      outline: none;
    }
    .split::after {
      content: '';
      position: absolute;
      left: 50%;
      top: 0;
      bottom: 0;
      width: 1px;
      transform: translateX(-50%);
      background: transparent;
      transition: background 120ms var(--ease);
    }
    .split:hover::after,
    .split.dragging::after,
    .split:focus-visible::after {
      background: var(--accent);
    }
    .side {
      display: flex;
      flex-direction: column;
      min-height: 0;
      background: var(--sidebar-bg);
      border-right: 1px solid var(--hairline);
    }
    .head {
      display: flex;
      align-items: center;
      gap: 2px;
      padding: 10px 8px 4px 4px;
    }
    .root {
      flex: 1;
      min-width: 0;
      display: flex;
      align-items: center;
      gap: 6px;
      color: var(--text);
      font-weight: 500;
      font-size: calc(13px * var(--text-scale, 1));
    }
    .rname {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
    .ibtn {
      width: 26px;
      height: 26px;
      flex: none;
      display: grid;
      place-items: center;
      border: 0;
      border-radius: 6px;
      background: none;
      color: var(--text-3);
      font-size: 15px;
    }
    .ibtn:hover,
    .ibtn.on {
      background: var(--hover);
      color: var(--text);
    }
    .filter {
      margin: 4px 10px 6px;
      height: 28px;
      padding: 0 8px;
      border: 1px solid var(--border);
      border-radius: 6px;
      background: none;
      outline: 0;
      color: var(--text);
      font: inherit;
      font-size: calc(12px * var(--text-scale, 1));
    }
    .filter:focus {
      border-color: var(--field-border);
    }
    .tree {
      flex: 1;
      min-height: 0;
      overflow: auto;
      padding: 0 6px 16px 4px;
      font-size: calc(13px * var(--text-scale, 1));
    }
    .row {
      width: 100%;
      height: 26px;
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 0 8px 0 0;
      border: 0;
      border-radius: 6px;
      background: none;
      color: var(--text-2);
      text-align: left;
      white-space: nowrap;
    }
    .row:hover {
      background: var(--hover);
      color: var(--text);
    }
    .row.sel {
      background: var(--selected);
      color: var(--text);
    }
    .row.dim {
      color: var(--text-3);
    }
    .row[data-git='m'] {
      color: var(--st-needs-you);
    }
    .row[data-git='a'] {
      color: var(--st-done);
    }
    .row[data-git='d'] {
      color: var(--danger);
    }
    .ind {
      flex: none;
      align-self: stretch;
      background: repeating-linear-gradient(
        90deg,
        transparent 0 7.5px,
        var(--border) 7.5px 8.5px,
        transparent 8.5px 16px
      );
    }
    .ic {
      flex: none;
      width: 16px;
      color: var(--text-3);
    }
    .row[data-git] .ic {
      color: inherit;
      opacity: 0.8;
    }
    .name {
      overflow: hidden;
      text-overflow: ellipsis;
    }
    .where {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      color: var(--text-3);
      font-size: calc(11.5px * var(--text-scale, 1));
    }
    .main {
      display: flex;
      flex-direction: column;
      min-width: 0;
      min-height: 0;
    }
    .tabs {
      height: 36px;
      flex: none;
      display: flex;
      align-items: center;
      gap: 2px;
      padding: 0 6px 0 8px;
      border-bottom: 1px solid var(--hairline);
      overflow-x: auto;
    }
    .grow {
      flex: 1;
    }
    .ftab {
      height: 28px;
      display: flex;
      align-items: center;
      flex: none;
      border-radius: 6px;
      color: var(--text-2);
      font-size: calc(12px * var(--text-scale, 1));
    }
    .ftab:hover {
      background: var(--hover);
    }
    .ftab.sel {
      background: var(--selected);
      color: var(--text);
    }
    .flabel {
      height: 100%;
      padding: 0 4px 0 10px;
      border: 0;
      background: none;
    }
    .fclose {
      width: 22px;
      height: 22px;
      margin-right: 3px;
      display: grid;
      place-items: center;
      border: 0;
      border-radius: 5px;
      background: none;
      color: var(--text-3);
    }
    .fclose:hover {
      background: var(--hover-strong);
      color: var(--text);
    }
    .fclose .dot {
      display: none;
      width: 6px;
      height: 6px;
      border-radius: 50%;
      background: var(--text-2);
    }
    .fclose.dirty:not(:hover) .x {
      display: none;
    }
    .fclose.dirty:not(:hover) .dot {
      display: block;
    }
    .banner {
      flex: none;
      display: flex;
      align-items: center;
      gap: 10px;
      padding: 6px 16px;
      background: var(--needs-you-bg);
      color: var(--text-2);
      font-size: calc(12px * var(--text-scale, 1));
    }
    .ndot {
      width: 6px;
      height: 6px;
      border-radius: 50%;
      background: var(--st-needs-you);
    }
    .btext {
      flex: 1;
    }
    .bbtn {
      height: 24px;
      padding: 0 10px;
      border: 1px solid var(--field-border);
      border-radius: 6px;
      background: none;
      color: var(--text);
    }
    .bbtn:hover {
      background: var(--button-hover);
    }
    .bbtn.quiet {
      border-color: transparent;
      color: var(--text-2);
    }
    .editor {
      flex: 1;
      min-height: 0;
    }
    .editor[hidden] {
      display: none;
    }
    .empty {
      padding: 24px 20px;
      color: var(--text-3);
      font-size: calc(12.5px * var(--text-scale, 1));
    }
    .empty.center {
      flex: 1;
      display: grid;
      place-items: center;
    }
    .foot {
      height: 28px;
      flex: none;
      display: flex;
      align-items: center;
      gap: 16px;
      padding: 0 16px;
      border-top: 1px solid var(--hairline);
      color: var(--text-3);
      font-size: calc(11px * var(--text-scale, 1));
      white-space: nowrap;
    }
    .foot .path {
      overflow: hidden;
      text-overflow: ellipsis;
    }
    .foot .err {
      color: var(--danger);
      overflow: hidden;
      text-overflow: ellipsis;
    }
    .savest {
      color: var(--text-2);
    }
  `,
})
export class FilesViewComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** The project's name, shown at the top of the tree. */
  readonly workspaceName = input('');
  readonly closed = output<void>();

  private readonly api = inject(HmuxApi);
  private readonly svc = inject(FilesViewService);
  private readonly injector = inject(Injector);
  private readonly hostRef = viewChild.required<ElementRef<HTMLElement>>('host');
  private readonly filterRef = viewChild<ElementRef<HTMLInputElement>>('filterInput');
  readonly searching = signal(false);
  protected readonly MIN_W = 180;
  protected readonly MAX_W = 640;
  protected readonly DEFAULT_W = 264;
  /** The tree's width, dragged by the divider; remembered across launches. */
  readonly treeWidth = signal(this.savedWidth());
  readonly dragging = signal(false);
  private stopDrag: (() => void) | undefined;

  /** Loaded folders: relative path ('' = top) -> entries. */
  private readonly children = signal(new Map<string, FileEntryDto[]>());
  private readonly expanded = signal(new Set<string>());
  readonly openFiles = signal<OpenFile[]>([]);
  readonly active = signal<string | null>(null);
  readonly query = signal('');
  readonly treeError = signal<string | null>(null);
  readonly saveError = signal<string | null>(null);
  readonly closing = signal<OpenFile | null>(null);
  /** path -> git letter, from the main checkout's status. */
  private readonly git = signal(new Map<string, string>());
  /** Bumped on every edit or cursor move (editor state lives outside signals). */
  private readonly tick = signal(0);

  private cm: Cm | null = null;
  private view: import('@codemirror/view').EditorView | null = null;
  private session: FilesSession | null = null;
  private poll: ReturnType<typeof setInterval> | null = null;
  private polling = false;
  /** Settles once the current project's session is restored and the editor code is in. */
  private ready: Promise<void> = Promise.resolve();

  readonly current = computed(() => {
    this.tick();
    const a = this.active();
    return this.openFiles().find((f) => f.path === a) ?? null;
  });

  readonly rows = computed<Row[]>(() => {
    const kids = this.children();
    const q = this.query().trim().toLowerCase();
    const out: Row[] = [];
    if (q) {
      // Filtering searches every folder loaded so far, flat, files only.
      for (const [dir, list] of kids) {
        for (const e of list) {
          const p = join(dir, e.name);
          if (!e.dir && p.toLowerCase().includes(q))
            out.push({
              path: p,
              name: e.name,
              label: e.name,
              dot: e.name.startsWith('.'),
              depth: 0,
              dir: false,
              ignored: e.ignored,
              open: false,
              where: dir || null,
            });
        }
      }
      return out.sort((a, b) => a.path.localeCompare(b.path)).slice(0, 500);
    }
    const open = this.expanded();
    const walk = (dir: string, depth: number) => {
      for (const e of kids.get(dir) ?? []) {
        const p = join(dir, e.name);
        const isOpen = e.dir && open.has(p);
        out.push({
          path: p,
          name: e.name,
          label: e.name.split('/').join(' / '),
          dot: e.name.startsWith('.'),
          depth,
          dir: e.dir,
          ignored: e.ignored,
          open: isOpen,
          where: null,
        });
        if (isOpen) walk(p, depth + 1);
      }
    };
    walk('', 0);
    return out;
  });

  readonly cursor = computed(() => {
    this.tick();
    const s = this.current()?.state;
    if (!s) return '';
    const head = s.selection.main.head;
    const line = s.doc.lineAt(head);
    return `Ln ${line.number}, Col ${head - line.from + 1}`;
  });

  readonly langName = computed(() => {
    const f = this.current();
    return f && this.cm ? this.cm.languageFor(f.path).name : '';
  });

  constructor() {
    // A new project: restore its session and load its tree.
    effect(() => {
      const ws = this.workspaceId();
      untracked(() => {
        // A request left over from another project is not opened later.
        const a = this.svc.asked();
        if (a && a.workspaceId !== ws) this.svc.asked.set(null);
        this.ready = this.load(ws);
      });
    });
    // Declared after the load, so `ready` is this project's by the time it runs.
    effect(() => {
      const ws = this.workspaceId();
      if (this.svc.asked()?.workspaceId === ws) untracked(() => void this.openAsked());
    });
    this.poll = setInterval(() => void this.check(), POLL_MS);
    this.svc.closeActive = () => this.closeActive();
  }

  private savedWidth(): number {
    try {
      const n = Number(localStorage.getItem(WIDTH_KEY));
      if (n) return Math.min(this.MAX_W, Math.max(this.MIN_W, n));
    } catch {
      /* storage off */
    }
    return this.DEFAULT_W;
  }

  setWidth(w: number): void {
    const n = Math.round(Math.min(this.MAX_W, Math.max(this.MIN_W, w)));
    this.treeWidth.set(n);
    try {
      localStorage.setItem(WIDTH_KEY, String(n));
    } catch {
      /* storage off: the width still changes for this session */
    }
  }

  startResize(e: PointerEvent): void {
    if (e.button !== 0) return;
    e.preventDefault();
    const x0 = e.clientX;
    const w0 = this.treeWidth();
    this.dragging.set(true);
    const move = (ev: PointerEvent) => this.setWidth(w0 + ev.clientX - x0);
    const end = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', end);
      window.removeEventListener('pointercancel', end);
      this.dragging.set(false);
      this.stopDrag = undefined;
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', end);
    window.addEventListener('pointercancel', end);
    this.stopDrag = end;
  }

  ngOnDestroy(): void {
    this.stopDrag?.();
    if (this.poll) clearInterval(this.poll);
    if (this.svc.closeActive) this.svc.closeActive = null;
    this.stash();
    this.view?.destroy();
  }

  base(p: string): string {
    return baseName(p);
  }

  gitState(path: string): string | null {
    return this.git().get(path) ?? null;
  }

  isDirty(f: OpenFile): boolean {
    return !!(f.state && f.saved && !f.state.doc.eq(f.saved));
  }

  private async load(ws: string): Promise<void> {
    this.stash();
    const s = (this.session = sessionFor(ws));
    // What was seen last time shows at once; a fresh listing replaces it behind the scenes.
    this.children.set(new Map(s.children));
    this.git.set(new Map(s.git));
    this.expanded.set(new Set(s.expanded));
    this.openFiles.set([...s.open]);
    this.active.set(s.active);
    this.cm ??= await import('./cm');
    if (ws !== this.workspaceId()) return;
    if (this.current()?.state) this.showActive();
    this.reloadTree();
  }

  /** Copy what the view holds back to the session (kept while the app runs). */
  private stash(): void {
    const s = this.session;
    if (!s) return;
    this.syncFromView();
    s.open = this.openFiles();
    s.active = this.active();
    s.expanded = new Set(this.expanded());
    s.children = this.children();
    s.git = this.git();
  }

  private async loadDir(dir: string): Promise<void> {
    const ws = this.workspaceId();
    try {
      const list = await this.api.filesList(ws, dir);
      if (ws !== this.workspaceId()) return;
      this.children.update((m) => new Map(m).set(dir, list));
      this.treeError.set(null);
    } catch (e) {
      if (dir === '') this.treeError.set(String(e));
      else this.expanded.update((s) => (s.delete(dir), new Set(s)));
    }
  }

  /** Re-list the top and every open folder, all at once, keeping the old rows until the new ones land. */
  reloadTree(): void {
    const dirs = ['', ...this.expanded()];
    void Promise.all(dirs.map((d) => this.loadDir(d))).then(() => {
      // Drop listings of folders that are closed now (they reload when opened).
      const keep = new Set(dirs);
      this.children.update((m) => new Map([...m].filter(([d]) => keep.has(d))));
    });
    void this.refreshGit();
  }

  async toggleDir(path: string): Promise<void> {
    if (this.expanded().has(path)) {
      this.expanded.update((s) => (s.delete(path), new Set(s)));
      return;
    }
    this.expanded.update((s) => new Set(s).add(path));
    if (!this.children().has(path)) await this.loadDir(path);
  }

  toggleSearch(): void {
    if (this.searching()) {
      this.searching.set(false);
      this.query.set('');
      return;
    }
    this.searching.set(true);
    afterNextRender(
      { read: () => this.filterRef()?.nativeElement.focus() },
      { injector: this.injector },
    );
  }

  /** Esc in the filter closes it (and keeps the view open). */
  closeSearch(e: Event): void {
    e.stopPropagation();
    this.searching.set(false);
    this.query.set('');
  }

  private async openAsked(): Promise<void> {
    await this.ready;
    const a = this.svc.asked();
    if (!a || a.workspaceId !== this.workspaceId()) return;
    this.svc.asked.set(null);
    // A tab left holding an error is read again: the file may be fine now.
    const stale = this.openFiles().find((f) => f.path === a.path && !f.state && f.note !== 'Loading…');
    await this.openFile(a.path);
    if (stale) await this.readInto(stale);
    // Already in front, openFile does nothing: the keyboard still goes to the editor.
    if (this.active() === a.path) this.showActive();
  }

  async openFile(path: string): Promise<void> {
    if (this.openFiles().some((f) => f.path === path)) {
      this.activate(path);
      return;
    }
    const f: OpenFile = {
      path,
      state: null,
      saved: null,
      version: null,
      note: 'Loading…',
      conflict: false,
    };
    this.openFiles.update((l) => [...l, f]);
    this.activate(path);
    await this.readInto(f);
    if (this.active() === path) this.showActive();
  }

  private async readInto(f: OpenFile): Promise<void> {
    try {
      const r = await this.api.fileRead(this.workspaceId(), f.path);
      f.version = r.version;
      f.conflict = false;
      if (r.text === null) {
        f.state = null;
        f.saved = null;
        const mb = (r.size / 1048576).toFixed(1);
        f.note = r.tooLarge
          ? `This file is ${mb} MB, too large to edit here (the limit is 10 MB).`
          : `This is a binary file (${mb} MB), so it can't be edited here.`;
      } else {
        f.state = this.cm!.makeState(
          r.text,
          f.path,
          () => void this.save(f.path),
          () => this.onEdit(),
        );
        f.saved = f.state.doc;
        f.note = null;
      }
    } catch (e) {
      f.state = null;
      f.note = String(e);
    }
    this.openFiles.update((l) => [...l]);
  }

  activate(path: string): void {
    if (this.active() === path) return;
    this.syncFromView();
    this.active.set(path);
    this.saveError.set(null);
    this.showActive();
  }

  /** Put the active file's state in the editor (made on first use). */
  private showActive(): void {
    const f = this.current();
    if (!f?.state || !this.cm) return;
    if (!this.view)
      this.view = new this.cm.EditorView({ state: f.state, parent: this.hostRef().nativeElement });
    else if (this.view.state !== f.state) this.view.setState(f.state);
    this.tick.update((n) => n + 1);
    // After the host is shown (it is hidden until a file has text).
    afterNextRender({ read: () => this.view?.focus() }, { injector: this.injector });
  }

  /** The editor's live state back into its open file. */
  private syncFromView(): void {
    if (!this.view) return;
    const f = this.openFiles().find((x) => x.path === this.active());
    if (f?.state) f.state = this.view.state;
  }

  private onEdit(): void {
    this.syncFromView();
    this.tick.update((n) => n + 1);
  }

  async save(path: string): Promise<void> {
    this.syncFromView();
    const f = this.openFiles().find((x) => x.path === path);
    if (!f?.state) return;
    const text = f.state.doc;
    try {
      const r = await this.api.fileWrite(
        this.workspaceId(),
        f.path,
        text.toString(),
        f.conflict ? null : f.version,
      );
      if (r.conflict) {
        f.conflict = true;
      } else {
        f.version = r.version;
        f.saved = text;
        f.conflict = false;
        this.saveError.set(null);
        void this.refreshGit();
      }
    } catch (e) {
      this.saveError.set('Not saved: ' + String(e));
    }
    this.tick.update((n) => n + 1);
  }

  async reloadTheirs(f: OpenFile): Promise<void> {
    await this.readInto(f);
    if (this.active() === f.path) this.showActive();
  }

  /** Keep the edits; the next ⌘S overwrites what is on disk. */
  keepMine(f: OpenFile): void {
    f.conflict = false;
    f.version = null;
    this.tick.update((n) => n + 1);
    this.view?.focus();
  }

  requestClose(f: OpenFile): void {
    this.syncFromView();
    if (this.isDirty(f)) this.closing.set(f);
    else this.closeFile(f.path);
  }

  closeFile(path: string): void {
    this.closing.set(null);
    const list = this.openFiles();
    const i = list.findIndex((f) => f.path === path);
    if (i < 0) return;
    const next = list.filter((f) => f.path !== path);
    this.openFiles.set(next);
    if (this.active() === path) {
      const n = next[Math.min(i, next.length - 1)] ?? null;
      this.active.set(null);
      if (n) this.activate(n.path);
    }
  }

  /** ⌘W while the view is up. */
  closeActive(): void {
    const f = this.current();
    if (f) this.requestClose(f);
  }

  private async refreshGit(): Promise<void> {
    try {
      const st = await this.api.gitStatus(this.workspaceId());
      const m = new Map<string, string>();
      for (const f of st?.files ?? []) {
        m.set(f.path, GIT[f.status] ?? 'm');
        // Folders holding a change are tinted too (a deletion still reads as a change there).
        for (let i = f.path.indexOf('/'); i > 0; i = f.path.indexOf('/', i + 1)) {
          if (!m.has(f.path.slice(0, i))) m.set(f.path.slice(0, i), 'm');
        }
      }
      this.git.set(m);
    } catch {
      /* not a repo: no letters */
    }
  }

  /** Pick up changes made on disk (an agent's edit) to the file in front. */
  private async check(): Promise<void> {
    if (this.polling || document.hidden) return;
    const f = this.current();
    if (!f?.version || f.conflict) return;
    this.polling = true;
    try {
      const v = await this.api.fileVersion(this.workspaceId(), f.path);
      if (v === null || v === f.version) return;
      this.syncFromView();
      if (this.isDirty(f)) {
        f.conflict = true;
        this.tick.update((n) => n + 1);
      } else {
        // Clean: follow the file, keeping the cursor where it was if it still fits.
        const head = f.state?.selection.main.head ?? 0;
        await this.readInto(f);
        if (f.state)
          f.state = f.state.update({
            selection: { anchor: Math.min(head, f.state.doc.length) },
          }).state;
        if (this.active() === f.path) this.showActive();
      }
      void this.refreshGit();
    } catch {
      /* gone or unreadable: leave the tab as it is */
    } finally {
      this.polling = false;
    }
  }
}
