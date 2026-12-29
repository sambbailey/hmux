import { LinkChangesComponent } from '../link/link-changes.component';
import { ChangeDetectionStrategy, Component, ElementRef, Injector, OnDestroy, afterNextRender, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type BranchDto, type GitStatusDto, type GraphCommitDto, type GraphDto, type StashDto, type TicketDto } from '../api.service';
import { FileView, fileRows, rowStat } from '../board/file-rows';
import type { DiffRow } from '../diff';
import { ago } from '../notifications.service';
import { GraphSeg, laneColor, layoutGraph } from '../git-graph';
import { GitBarComponent } from './git-bar.component';
import { PaneClipboard } from '../clipboard';
import { GitChangesComponent, listFile } from './git-changes.component';
import { GitDiffComponent, workingRows } from './git-diff.component';
import { GitFilesComponent, type ListFile, listOrder } from './git-files.component';
import { GitNewBranchComponent } from './git-new-branch.component';
import { GitSidebarComponent } from './git-sidebar.component';
import { GitStripComponent } from './git-strip.component';
import { GitViewService } from './git-view.service';
import { ticketLabel } from '../board/ticket-card.component';

/** Commits per page of history. */
export const GRAPH_PAGE = 400;
/** Background fetch while the Git view is open. */
const FETCH_MS = 5 * 60_000;
const POLL_MS = 30_000;
/** A detail pane says Loading… only after this long. */
const SLOW_MS = 300;
const RH = 32;
const MID = RH / 2;
const LW = 14;
const PAD = 10;
/** Under this width the three columns are unreadable: one shows at a time. */
const NARROW_PX = 760;
/** Pseudo-commit for the main checkout's uncommitted changes. */
const WORKING = 'working-tree';

interface MenuItem {
  label: string;
  danger?: boolean;
  run: () => void;
}

interface LogRow {
  c: GraphCommitDto;
  lane: number;
  color: string;
  paths: { d: string; color: string }[];
  ticket: TicketDto | null;
  branch: string | null;
  working: boolean;
}

function x(lane: number): number {
  return PAD + lane * LW;
}

/** SVG path for one segment of a row. */
function segPath(s: GraphSeg): string {
  const [y1, y2] = s.half === 'top' ? [0, MID] : [MID, RH];
  const [x1, x2] = [x(s.from), x(s.to)];
  if (x1 === x2) return `M${x1} ${y1}V${y2}`;
  return `M${x1} ${y1}C${x1} ${y1 + MID * 0.8} ${x2} ${y2 - MID * 0.8} ${x2} ${y2}`;
}

/**
 * Git on one screen: the top bar (branch, ahead/behind, Fetch, Pull, Push),
 * the branches (Local, with ticket branches named by their ticket, and
 * Origin), a lane graph of every branch's history topped by the uncommitted
 * work, and the picked row's detail: the changes pane for uncommitted work,
 * or a commit's files with inline diffs.
 */
@Component({
  selector: 'hmx-git-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [LinkChangesComponent, GitFilesComponent, GitDiffComponent, GitBarComponent, GitChangesComponent, GitNewBranchComponent, GitSidebarComponent, GitStripComponent],
  host: {
    '(window:focus)': 'reload()',
    '(window:click)': 'menu.set(null)',
    '(window:contextmenu)': 'onWindowContext($event)',
    '(window:keydown.escape)': 'menu.set(null)',
    '(keydown.escape)': 'onEscape($event)',
    '(document:keydown)': 'onFileKey($event)',
    '[class.filemode]': '!!openPath()',
    '[class.comparing]': 'comparing()',
    '[class.narrow]': 'narrow()',
    '[attr.data-pane]': 'pane()',
  },
  template: `
    <hmx-git-bar [workspaceId]="workspaceId()" [status]="status()" [graph]="graph()" [autoPush]="svc.autoPush()" (closed)="closed.emit()" (changed)="onChanged()" />
    <hmx-git-sidebar [workspaceId]="workspaceId()" [graph]="graph()" [status]="status()" [tickets]="tickets()" [selectedBranch]="selectedBranch()" [selectedStash]="stashHash()" [colors]="branchColors()" [(mergeConflicts)]="mergeConflicts" (pickBranch)="pickBranch($event)" (pickTag)="pickTag($event.hash)" (pickStash)="pickStash($event)" (retarget)="onRetarget($event)" (changed)="onChanged()" />
    @if (comparing()) {
      <hmx-link-changes class="compare" [workspaceId]="workspaceId()" />
    }
    @if (narrow() && !comparing() && !openPath()) {
      <div class="panes hmx-seg" role="group" aria-label="Git view column">
        @for (p of PANES; track p.id) {
          <button type="button" [attr.aria-pressed]="pane() === p.id" (click)="showPane(p.id)">{{ p.label }}</button>
        }
      </div>
    }
    <section class="main" aria-label="History">
      @if (!loaded()) {
        <div class="skel" aria-busy="true" aria-label="Loading commits">
          @for (n of SKELETON; track n) {
            <div class="sk"><i [style.width.%]="40 + ((n * 17) % 45)"></i></div>
          }
        </div>
      } @else if (!graph() && loadError()) {
        <div class="empty err" [title]="loadError()">{{ loadError() }}</div>
      } @else if (!graph()) {
        <div class="empty">This folder is not a git repository.</div>
      } @else if (!rows().length) {
        <div class="empty">No commits yet.</div>
      } @else {
        <div class="log" role="listbox" aria-label="Commits" tabindex="0" (keydown)="onLogKey($event)">
          @for (r of rows(); track r.c.hash) {
            <div
              class="crow"
              role="option"
              [attr.data-hash]="r.c.hash"
              [class.sel]="selected() === r.c.hash"
              [class.merge]="r.c.parents.length > 1"
              [class.working]="r.working"
              [attr.aria-selected]="selected() === r.c.hash"
              (click)="openCommit(r.c.hash)"
              (contextmenu)="onCommitContext(r.c, $event)"
            >
              <svg class="g" [attr.width]="graphWidth()" height="32" aria-hidden="true">
                @for (p of r.paths; track $index) {
                  <path [attr.d]="p.d" [attr.stroke]="p.color" fill="none" stroke-width="1.5" />
                }
                @if (r.working) {
                  <circle [attr.cx]="cx(r.lane)" cy="16" r="4" fill="var(--pane-bg)" [attr.stroke]="r.color" stroke-width="1.5" stroke-dasharray="2 2" />
                } @else if (r.c.parents.length > 1) {
                  <circle [attr.cx]="cx(r.lane)" cy="16" r="4.5" fill="var(--pane-bg)" [attr.stroke]="r.color" stroke-width="2" />
                } @else {
                  <circle [attr.cx]="cx(r.lane)" cy="16" r="4" [attr.fill]="r.color" />
                }
                @if (r.c.head) {
                  <circle [attr.cx]="cx(r.lane)" cy="16" r="7.5" fill="none" [attr.stroke]="r.color" stroke-opacity="0.45" stroke-width="1.5" />
                }
              </svg>
              <span class="subj">{{ r.c.subject }}</span>
              <span class="refs">
                @for (ref of r.c.refs; track ref) {
                  <span class="ref mono" [class.remote]="isRemote(ref)" [style.--c]="refColor(ref, r)" [title]="ref">{{ refLabel(ref) }}</span>
                }
                @for (t of r.c.tags; track t) {
                  <span class="ref tag mono">{{ t }}</span>
                }
              </span>
              <span class="tk mono">{{ r.ticket ? label(r.ticket) : '' }}</span>
              <span class="sha mono">{{ r.c.short }}</span>
              <span class="when mono">{{ r.working ? 'now' : when(r.c.timeSecs) }}</span>
            </div>
          }
          @if (graph()?.more) {
            <div class="more">
              Showing the newest {{ limit() }} commits.
              <button type="button" class="bbtn" (click)="loadMore()">Show more</button>
            </div>
          }
        </div>
      }
    </section>
    <aside class="detail" [attr.aria-label]="selected() === WORKING ? 'Uncommitted changes' : selectedStash() ? 'Stash' : 'Commit'">
      @if (selectedStash(); as st) {
        <div class="dh">
          <h2 class="dt">{{ st.message }}</h2>
          <div class="smeta"><span class="mono sname">{{ st.name }}</span><span>on {{ st.branch }} · {{ when(st.timeSecs) }} ago</span></div>
          <div class="sact">
            <button type="button" class="hmx-gbtn" [disabled]="!!svc.busy()" (click)="svc.stashApply(workspaceId(), st, false)">Apply</button>
            <button type="button" class="hmx-gbtn" [disabled]="!!svc.busy()" (click)="svc.stashApply(workspaceId(), st, true)">Pop</button>
            <button type="button" class="hmx-gbtn danger" [disabled]="!!svc.busy()" (click)="svc.dropAsk.set(st)">Drop</button>
          </div>
        </div>
        <div class="files">
          @if (filesError(); as e) {
            <div class="error">{{ e }}</div>
          } @else if (files(); as fs) {
            @if (fs.length) {
              <hmx-git-files [files]="listed()" [selected]="openPath()" (open)="openFile($event)" />
            } @else {
              <div class="muted pad">No file changes.</div>
            }
          } @else if (filesSlow()) {
            <div class="muted pad">Loading…</div>
          }
        </div>
      } @else if (selected() === WORKING && graph()) {
        <hmx-git-changes [workspaceId]="workspaceId()" [claude]="claude()" [selected]="openPath()" (open)="openFile($event)" (changed)="onChanged()" (openTicket)="openTicket.emit($event)" />
      } @else if (selectedCommit(); as c) {
        <div class="dh">
          @if (c.refs.length || c.tags.length) {
            <div class="refs">
              @for (ref of c.refs; track ref) {
                <span class="ref mono" [class.remote]="isRemote(ref)" [style.--c]="refColor(ref, selectedRow())">{{ ref }}</span>
              }
              @for (t of c.tags; track t) {
                <span class="ref tag mono">{{ t }}</span>
              }
            </div>
          }
          <h2 class="dt">{{ c.subject }}</h2>
          <dl class="kv">
            <dt>Commit</dt>
            <dd class="mono">{{ c.short }}</dd>
            @if (c.parents.length) {
              <dt>{{ c.parents.length > 1 ? 'Parents' : 'Parent' }}</dt>
              <dd>
                @for (p of c.parents; track p) {
                  <button type="button" class="hmx-tag mono plink" [title]="p" (click)="pick(p)">{{ p.slice(0, 7) }}</button>
                }
              </dd>
            }
            <dt>Author</dt>
            <dd>{{ c.author }} · {{ when(c.timeSecs) }} ago</dd>
          </dl>
          @if (selectedRow()?.ticket; as t) {
            <button type="button" class="tchip" (click)="openTicket.emit(t.id)">
              <span class="mono muted">{{ label(t) }}</span>
              <span class="tt">{{ t.title }}</span>
              <span class="muted">Open ›</span>
            </button>
          }
        </div>
        <div class="files">
          @if (filesError(); as e) {
            <div class="error">{{ e }}</div>
          } @else if (files(); as fs) {
            @if (fs.length) {
              <hmx-git-files [files]="listed()" [selected]="openPath()" (open)="openFile($event)" />
            } @else {
              <div class="muted pad">No file changes.</div>
            }
          } @else if (filesSlow()) {
            <div class="muted pad">Loading…</div>
          }
        </div>
      }
    </aside>
    @if (openPath(); as p) {
      <hmx-git-diff class="dv" [path]="p" [rows]="openRows()" [note]="openNote()" [backLabel]="narrow() ? 'Changes' : 'History'" (back)="closeFile()" />
    }
    <hmx-git-strip />
    <hmx-git-new-branch [workspaceId]="workspaceId()" (done)="onChanged()" />
    @if (menu(); as m) {
      <div class="bmenu hmx-pop" role="menu" [style.left.px]="m.x" [style.top.px]="m.y" (click)="$event.stopPropagation()">
        @for (it of m.items; track it.label) {
          @if (it.danger && !$first) { <div class="msep"></div> }
          <button type="button" role="menuitem" class="mi" [class.danger]="it.danger" (click)="runItem(it)">{{ it.label }}</button>
        }
      </div>
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 21; display: grid; grid-template-columns: 224px minmax(0, 1fr) min(400px, 34%); grid-template-rows: auto minmax(0, 1fr) auto; background: var(--pane-bg); outline: none; }
    hmx-git-strip { grid-column: 1 / -1; }
    button { font: inherit; color: inherit; cursor: default; }
    :is(button, [tabindex]):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); }
    .muted { color: var(--text-3); }
    .pad { padding: 8px; }
    .empty { padding: 24px 20px; color: var(--text-3); }
    .empty.err { color: var(--danger); overflow-wrap: anywhere; }
    .error { padding: 8px 16px; color: var(--danger); white-space: pre-wrap; overflow-wrap: anywhere; }

    .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; border-left: 1px solid var(--hairline); }
    .log { flex: 1; min-height: 0; overflow: auto; padding: 6px 0 24px; outline: none; }
    .crow { height: 32px; display: flex; align-items: center; gap: 10px; padding-right: 14px; color: var(--text-2); font-size: calc(13px * var(--text-scale, 1)); }
    .crow:hover { background: var(--hover); }
    .crow.sel { background: var(--selected); color: var(--text); }
    .crow.merge .subj { color: var(--text-3); }
    .g { flex: none; overflow: visible; }
    .refs { display: flex; gap: 4px; flex: none; max-width: 40%; overflow: hidden; }
    .ref { --c: var(--text-2); font-size: calc(10.5px * var(--text-scale, 1)); line-height: 16px; padding: 0 6px; border-radius: 8px; white-space: nowrap; max-width: 160px; overflow: hidden; text-overflow: ellipsis; color: var(--c); background: color-mix(in srgb, var(--c) 14%, transparent); }
    .ref.remote { background: transparent; border: 1px solid var(--border); color: var(--text-3); line-height: 14px; }
    .ref.tag { color: var(--text-2); background: var(--hover-strong); }
    .subj { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .tk { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .tk:empty { display: none; }
    .sha { flex: none; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .when { flex: none; width: 44px; text-align: right; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .more { display: flex; align-items: center; gap: 12px; padding: 12px 20px; color: var(--text-3); }

    .detail { border-left: 1px solid var(--hairline); background: var(--sidebar-bg); display: flex; flex-direction: column; min-height: 0; overflow: auto; }
    .dh { padding: 18px 18px 14px; display: flex; flex-direction: column; gap: 12px; border-bottom: 1px solid var(--hairline); }
    .dh .refs { max-width: none; flex-wrap: wrap; }
    .dt { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; line-height: 1.35; color: var(--text); overflow-wrap: anywhere; }
    .kv { display: grid; grid-template-columns: 72px minmax(0, 1fr); row-gap: 6px; margin: 0; font-size: calc(12px * var(--text-scale, 1)); }
    .kv dt { color: var(--text-3); }
    .kv dd { margin: 0; color: var(--text-2); display: flex; gap: 8px; flex-wrap: wrap; }
    .plink { text-transform: none; letter-spacing: 0; font-weight: 400; font-size: calc(11.5px * var(--text-scale, 1)); padding: 0 6px; min-height: 18px; font-family: var(--font-mono); }
    .plink:hover { background: var(--hover-strong); color: var(--text); }
    .skel { padding: 6px 0; }
    .sk { height: 32px; display: flex; align-items: center; padding: 0 14px 0 34px; }
    .sk i { height: 10px; border-radius: 4px; background: var(--hover); }
    .tchip { display: flex; align-items: center; gap: 10px; padding: 9px 12px; border: 0; border-radius: 8px; background: var(--hover); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .tchip:hover { background: var(--selected); }
    .tt { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
    .files { padding: 4px 2px 24px; }
    :host(.filemode) { grid-template-columns: 224px minmax(0, 300px) minmax(0, 1fr); }
    :host(.filemode) .main { display: none; }
    :host(.comparing) .main, :host(.comparing) .detail { display: none; }
    .compare { grid-column: 2 / -1; grid-row: 2; }
    :host(.narrow) { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto auto minmax(0, 1fr) auto; }
    :host(.narrow) :is(hmx-git-sidebar, .main, .detail, .dv, .compare) { grid-column: 1; grid-row: 3; }
    :host(.narrow) hmx-git-strip { grid-row: 4; }
    :host(.narrow:not([data-pane='branches'])) hmx-git-sidebar, :host(.narrow:not([data-pane='history'])) .main, :host(.narrow:not([data-pane='changes'])) .detail { display: none; }
    :host(.narrow.filemode) :is(hmx-git-sidebar, .main, .detail), :host(.narrow.comparing) :is(hmx-git-sidebar, .main, .detail) { display: none; }
    :host(.narrow) :is(.main, .detail) { border-left: 0; }
    :host(.narrow) .sha { display: none; }
    :host(.narrow) .refs { max-width: 30%; }
    .panes { grid-row: 2; justify-self: start; margin: 8px 12px; }
    .smeta { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .sname { color: var(--text-2); }
    .sact { display: flex; gap: 6px; }
    .hmx-gbtn.danger { border-color: var(--danger-line); color: var(--danger); }
  `,
})
export class GitViewComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Claude is added. */
  readonly claude = input(true);
  /** Bump to reload (after a commit or push elsewhere). */
  readonly refresh = input(0);
  readonly closed = output<void>();
  readonly openTicket = output<number>();
  /** A commit, push or branch change happened here. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly clipboard = inject(PaneClipboard);
  private readonly injector = inject(Injector);

  protected readonly PANES = [{ id: 'branches', label: 'Branches' }, { id: 'history', label: 'History' }, { id: 'changes', label: 'Changes' }] as const;
  /** Too narrow for three columns. */
  protected readonly narrow = signal(false);
  /** The column shown while narrow. */
  protected readonly pane = signal<'branches' | 'history' | 'changes'>('history');
  private readonly resizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(([e]) => {
    // Zero means hidden, not narrow.
    if (e.contentRect.width) this.narrow.set(e.contentRect.width < NARROW_PX);
  });
  protected readonly loaded = signal(false);
  protected readonly graph = signal<GraphDto | null>(null);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly tickets = signal<TicketDto[]>([]);
  protected readonly limit = signal(GRAPH_PAGE);
  protected readonly WORKING = WORKING;
  protected readonly SKELETON = [0, 1, 2, 3, 4, 5, 6, 7];
  /** The files take over 300 ms: only then does the detail say Loading…. */
  protected readonly filesSlow = signal(false);
  /** The picked row; the uncommitted work on open. */
  protected readonly selected = signal<string | null>(WORKING);
  protected readonly comparing = computed(() => this.svc.compare() === this.workspaceId());
  protected readonly selectedBranch = signal<string | null>(null);
  /** The stash open in the detail (by hash), instead of a commit. */
  protected readonly stashHash = signal<string | null>(null);
  protected readonly selectedStash = computed(() => {
    const h = this.stashHash();
    return h ? (this.svc.stashes().find((s) => s.hash === h) ?? null) : null;
  });
  protected readonly files = signal<FileView[] | null>(null);
  /** The commit's (or stash's) files as the list shows them. */
  protected readonly listed = computed<ListFile[]>(() => (this.files() ?? []).map((f) => {
    const [added, removed] = rowStat(f.rows);
    return { path: f.path, status: f.status, added: f.rows ? added : null, removed: f.rows ? removed : null };
  }));
  /** The file whose diff fills the screen in place of the graph; null shows the graph. */
  protected readonly openPath = signal<string | null>(null);
  /** The open uncommitted file's diff rows (null while loading) and any note. */
  private readonly wRows = signal<DiffRow[] | null>(null);
  private readonly wNote = signal('');
  private readonly working = computed(() => this.selected() === WORKING && !this.selectedStash());
  /** Files in list order, for ↑↓. */
  private readonly order = computed(() => listOrder(this.working() ? (this.status()?.files ?? []).map(listFile) : this.listed()));
  protected readonly openRows = computed<DiffRow[] | null>(() => {
    const p = this.openPath();
    if (!p) return null;
    if (this.working()) return this.wRows();
    return this.files()?.find((f) => f.path === p)?.rows ?? null;
  });
  protected readonly openNote = computed(() => {
    const p = this.openPath();
    if (!p) return '';
    if (this.working()) return this.wNote() || (this.wRows() ? '' : 'Loading…');
    const f = this.files()?.find((x) => x.path === p);
    return !f ? 'Loading…' : f.rows ? '' : 'Diff not shown (binary or too large).';
  });
  protected readonly filesError = signal('');

  protected readonly dirty = computed(() => this.status()?.files.length ?? 0);
  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));
  private readonly ticketById = computed(() => new Map(this.tickets().map((t) => [t.id, t])));
  private readonly headHash = computed(() => this.graph()?.commits.find((c) => c.head)?.hash ?? null);

  /** Every branch's commits, topped by the uncommitted work. */
  private readonly commits = computed<GraphCommitDto[]>(() => {
    const g = this.graph();
    if (!g) return [];
    const head = this.headHash();
    if (!head) return g.commits;
    const n = this.dirty();
    const subject = n ? `${n} changed ${n === 1 ? 'file' : 'files'}` : 'No uncommitted changes';
    const w: GraphCommitDto = { hash: WORKING, short: '', parents: [head], subject, author: '', timeSecs: 0, refs: [], tags: [], head: false };
    return [w, ...g.commits];
  });

  private readonly layout = computed(() => {
    const g = this.graph();
    const list = this.commits();
    const mainTip = g?.branches.find((b) => !b.remote && b.name === g.defaultBranch)?.hash ?? null;
    // Uncommitted work on the default branch sits at the top of its lane.
    const seed = mainTip && mainTip === this.headHash() ? WORKING : mainTip;
    return layoutGraph(list, seed);
  });

  protected readonly graphWidth = computed(() => PAD * 2 + Math.max(0, this.layout().lanes - 1) * LW);

  protected readonly rows = computed<LogRow[]>(() => {
    const list = this.commits();
    const byHash = new Map(list.map((c) => [c.hash, c]));
    return this.layout().rows.map((r, i) => {
      const c = list[i];
      const tip = byHash.get(r.tip);
      const branch = this.laneBranch(tip);
      return {
        c,
        lane: r.lane,
        color: laneColor(r.color),
        paths: r.segs.map((s) => ({ d: segPath(s), color: laneColor(s.color) })),
        ticket: this.ticketFor(c, branch),
        branch,
        working: c.hash === WORKING,
      };
    });
  });

  /** Lane color of each branch's tip, so the sidebar dots match the graph. */
  private readonly tipColors = computed(() => new Map(this.rows().map((r) => [r.c.hash, r.color])));

  protected readonly selectedRow = computed(() => this.rows().find((r) => r.c.hash === this.selected()) ?? null);
  protected readonly selectedCommit = computed(() => {
    const r = this.selectedRow();
    return r && !r.working ? r.c : null;
  });

  private seq = 0;
  private filesSeq = 0;
  private inflight = false;
  private again = false;
  private alive = true;
  private readonly cache = new Map<string, FileView[]>();
  private readonly timer = setInterval(() => this.reload(), POLL_MS);
  private readonly fetchTimer = setInterval(() => void this.svc.fetch(this.workspaceId(), true).catch(() => {}), FETCH_MS);

  constructor() {
    this.resizes?.observe(this.host.nativeElement);
    // Undo/redo, the note, popovers and stashes belong to one workspace.
    effect(() => {
      const ws = this.workspaceId();
      untracked(() => {
        this.svc.enterWs(ws);
        this.pane.set('history');
      });
    });
    effect(() => {
      this.workspaceId();
      this.refresh();
      this.limit();
      this.svc.tick();
      untracked(() => void this.reload());
    });
    // Fetch quietly on open (per workspace) and every few minutes while open.
    effect(() => {
      const ws = this.workspaceId();
      untracked(() => void this.svc.fetch(ws, true).catch(() => {}));
    });
    // Load the picked commit's files.
    effect(() => {
      const hash = this.selectedStash()?.hash ?? this.selectedCommit()?.hash ?? null;
      const ws = this.workspaceId();
      untracked(() => this.loadFiles(ws, hash));
    });
    // An open uncommitted file: load its diff, and again when the status refreshes.
    effect(() => {
      const p = this.openPath();
      const st = this.status();
      if (!p || !this.working()) return;
      untracked(() => {
        if (st && !st.files.some((f) => f.path === p)) {
          this.closeFile();
          return;
        }
        this.loadWorking(p);
      });
    });
    // The open stash was dropped or popped: back to the uncommitted changes.
    effect(() => {
      if (this.stashHash() && !this.selectedStash()) {
        untracked(() => {
          this.stashHash.set(null);
          this.selected.set(WORKING);
        });
      }
    });
    // A branch asked for (from a ticket) once the graph is in.
    effect(() => {
      const want = this.svc.focusBranch();
      const g = this.graph();
      if (!want || !g) return;
      untracked(() => {
        const b = g.branches.find((x) => x.name === want);
        this.svc.focusBranch.set(null);
        if (b) this.pickBranch(b);
      });
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
    this.resizes?.disconnect();
    clearInterval(this.timer);
    clearInterval(this.fetchTimer);
  }

  /** Refresh graph, status and tickets; one request at a time. */
  reload(): Promise<void> {
    if (this.inflight) {
      this.again = true;
      return Promise.resolve();
    }
    this.inflight = true;
    const ws = this.workspaceId();
    const seq = ++this.seq;
    return Promise.all([
      this.api.gitGraph(ws, this.limit()),
      this.api.gitStatus(ws).catch(() => null),
      this.api.boardState(ws).then((b) => b.tickets).catch(() => [] as TicketDto[]),
      this.api.gitMergeStatus(ws).catch(() => null),
    ])
      .then(([g, s, t, m]) => {
        if (!this.alive || seq !== this.seq) return;
        this.graph.set(g);
        this.status.set(s);
        this.tickets.set(t);
        this.mergeConflicts.set(m);
        this.loadError.set('');
        const sel = this.selected();
        if (sel !== WORKING && sel !== null && !g?.commits.some((c) => c.hash === sel)) this.selected.set(WORKING);
      })
      .catch((e: unknown) => {
        if (this.alive && seq === this.seq) this.loadError.set(e instanceof Error ? e.message : String(e));
      })
      .finally(() => {
        if (!this.alive) return;
        this.loaded.set(true);
        this.inflight = false;
        if (this.again) {
          this.again = false;
          void this.reload();
        }
      });
  }

  protected loadMore(): void {
    this.limit.update((n) => n + GRAPH_PAGE);
  }

  protected onChanged(): void {
    this.cache.clear();
    this.changed.emit();
    void this.reload();
  }

  /** The switcher: History comes back with the picked row in view. */
  protected showPane(id: 'branches' | 'history' | 'changes'): void {
    this.pane.set(id);
    const sel = this.selected();
    if (id === 'history' && sel) this.scrollTo(sel);
  }

  /** A commit row was chosen: while narrow, on to its files. */
  protected openCommit(hash: string): void {
    this.pick(hash);
    this.pane.set('changes');
  }

  protected pick(hash: string): void {
    this.openPath.set(null);
    this.selectedBranch.set(null);
    this.stashHash.set(null);
    this.selected.set(hash);
    this.scrollTo(hash);
  }

  /** A stash row: no commit is picked; the detail shows the stash. */
  protected pickStash(s: StashDto): void {
    this.openPath.set(null);
    this.selectedBranch.set(null);
    this.selected.set(null);
    this.stashHash.set(s.hash);
    this.pane.set('changes');
  }

  protected pickTag(hash: string): void {
    this.pick(hash);
    this.pane.set('history');
  }

  protected pickBranch(b: BranchDto): void {
    this.openPath.set(null);
    this.stashHash.set(null);
    this.selected.set(b.hash);
    this.selectedBranch.set(b.name);
    this.pane.set('history');
    this.scrollTo(b.hash);
  }

  protected openFile(path: string): void {
    if (this.openPath() !== path) {
      this.wRows.set(null);
      this.wNote.set('');
    }
    this.openPath.set(path);
  }

  protected closeFile(): void {
    const p = this.openPath();
    this.openPath.set(null);
    // After the render: while narrow the list is hidden until then.
    if (p) afterNextRender(() => this.host.nativeElement.querySelector<HTMLElement>(`.detail [data-path="${CSS.escape(p)}"]`)?.focus(), { injector: this.injector });
  }

  /**
   * While a diff is open: ↑↓ walk the files, Esc goes back to the graph
   * (not while typing). On the document, so it works when focus is on the
   * page (WebKit does not focus a clicked button). The app's own Esc,
   * which closes the Git screen, steps aside while `.filemode` is on.
   */
  protected onFileKey(e: KeyboardEvent): void {
    if (!this.openPath() || e.defaultPrevented) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest?.('input, textarea, select, [contenteditable]')) return;
    if (e.key === 'Escape') {
      if (this.menu() || this.svc.newBranch() || document.querySelector('hmx-git-view hmx-confirm-dialog, hmx-git-changes .cmenu')) return;
      e.preventDefault();
      this.closeFile();
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const list = this.order();
    const i = list.indexOf(this.openPath()!);
    const next = list[Math.max(0, Math.min(list.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    e.preventDefault();
    if (!next) return;
    this.openFile(next);
    // Focus follows, so the ring never sits on the old row.
    if (t?.closest?.('.detail')) queueMicrotask(() => this.host.nativeElement.querySelector<HTMLElement>(`.detail [data-path="${CSS.escape(next)}"]`)?.focus());
  }

  private diffSeq = 0;
  private loadWorking(path: string): void {
    const seq = ++this.diffSeq;
    this.api.gitFileDiff(this.workspaceId(), path).then(
      (d) => {
        if (!this.alive || seq !== this.diffSeq || this.openPath() !== path) return;
        this.wNote.set(d.binary ? 'Binary file.' : d.tooLarge ? 'Too large to show.' : '');
        this.wRows.set(workingRows(d));
      },
      (e: unknown) => {
        if (this.alive && seq === this.diffSeq && this.openPath() === path) this.wNote.set(e instanceof Error ? e.message : String(e));
      },
    );
  }

  protected onLogKey(e: KeyboardEvent): void {
    if (e.key === 'Enter' && this.selected() !== null) {
      e.preventDefault();
      this.pane.set('changes');
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const rows = this.rows();
    const i = rows.findIndex((r) => r.c.hash === this.selected());
    const next = rows[Math.max(0, Math.min(rows.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    if (next) this.pick(next.c.hash);
  }

  protected cx(lane: number): number {
    return x(lane);
  }

  protected when(secs: number): string {
    return ago(secs * 1000, Date.now());
  }

  /** Any commit offers a branch from it and its SHA; the HEAD commit adds Undo commit when git says it can be taken back. */
  protected async onCommitContext(c: GraphCommitDto, e: MouseEvent): Promise<void> {
    e.preventDefault();
    this.ownContext = e;
    this.menu.set(null);
    if (c.hash === WORKING) return;
    const [x, y] = [e.clientX, e.clientY];
    const anchor = e.currentTarget as HTMLElement;
    const items: MenuItem[] = [
      { label: 'Create branch here…', run: () => this.svc.askNewBranch(c.hash, anchor) },
      { label: 'Copy SHA', run: () => void this.copySha(c) },
    ];
    if (c.head) {
      const last = await this.api.gitLastCommit(this.workspaceId()).catch(() => null);
      if (!this.alive) return;
      if (last?.undoable && last.hash === c.hash) items.push({ label: 'Undo commit', run: () => void this.undoCommit(c) });
    }
    if (this.ownContext === e) this.menu.set({ x, y, items });
  }

  /** The sidebar's right-click menu opened (or any other): this one closes. */
  protected onWindowContext(e: Event): void {
    if (e !== this.ownContext) this.menu.set(null);
  }
  private ownContext: Event | null = null;

  private async copySha(c: GraphCommitDto): Promise<void> {
    try {
      await this.clipboard.writeText(c.hash);
      this.svc.say(`Copied ${c.short}.`);
    } catch (e) {
      this.svc.fail(e instanceof Error ? e.message : String(e));
    }
  }

  protected runItem(it: MenuItem): void {
    this.menu.set(null);
    it.run();
  }

  /** Take back the HEAD commit (its changes stay in the files) and show the uncommitted row with Redo. */
  private async undoCommit(c: GraphCommitDto): Promise<void> {
    if (this.svc.busy()) return;
    this.clearErr();
    this.svc.busy.set('undo');
    try {
      const r = await this.api.gitUndoCommit(this.workspaceId(), c.hash);
      this.svc.undone.set({ ...r, hash: c.hash, short: c.short });
      this.svc.sayUndid(this.workspaceId());
      this.selected.set(WORKING);
      this.stashHash.set(null);
      this.selectedBranch.set(null);
    } catch (e) {
      if (this.alive) this.svc.fail(e instanceof Error ? e.message : String(e));
    } finally {
      this.svc.busy.set(null);
    }
    if (!this.alive) return;
    this.cache.clear();
    this.changed.emit();
    this.svc.tick.update((n) => n + 1);
  }

  protected readonly label = ticketLabel;

  protected isRemote(ref: string): boolean {
    return !!this.graph()?.branches.some((b) => b.remote && b.name === ref);
  }

  /** `hmux/t-35-prefetch…` shows as `T-35` when it is a ticket's branch. */
  protected refLabel(ref: string): string {
    const t = this.ticketByBranch().get(ref);
    return t ? ticketLabel(t) : ref;
  }

  protected refColor(ref: string, r: LogRow | null): string {
    const b = this.graph()?.branches.find((x) => x.name === ref && !x.remote);
    return (b && this.tipColors().get(b.hash)) ?? r?.color ?? 'var(--text-2)';
  }

  /** Each local branch's lane color, for the sidebar's dots. */
  protected readonly branchColors = computed(() => new Map((this.graph()?.branches ?? []).flatMap((b) => { const c = this.tipColors().get(b.hash); return c ? [[b.name, c] as const] : []; })));

  /** The sidebar renamed or deleted the open branch. */
  protected onRetarget(e: { from: string; to: string | null }): void {
    if (this.selectedBranch() === e.from) this.selectedBranch.set(e.to);
  }

  /** The open right-click menu on a commit row: viewport position and its items. */
  protected readonly menu = signal<{ x: number; y: number; items: MenuItem[] } | null>(null);

  /** Conflicted files of a merge in progress, else null. */
  protected readonly mergeConflicts = signal<string[] | null>(null);
  /** The last refresh failed (a poll or a reload); shown in the pane, never in the strip. */
  protected readonly loadError = signal('');

  private clearErr(): void {
    this.svc.clearErr();
  }

  /** The lane's branch: a local ref at its tip, else any ref there. */
  private laneBranch(tip: GraphCommitDto | undefined): string | null {
    if (!tip) return null;
    const remotes = new Set((this.graph()?.branches ?? []).filter((b) => b.remote).map((b) => b.name));
    return tip.refs.find((r) => !remotes.has(r)) ?? tip.refs[0] ?? null;
  }

  /** The ticket a commit belongs to: its lane's ticket branch, else a `T-n:` subject. */
  private ticketFor(c: GraphCommitDto, branch: string | null): TicketDto | null {
    const byBranch = branch ? this.ticketByBranch().get(branch) : undefined;
    if (byBranch) return byBranch;
    const m = /^T-(\d+)\b/.exec(c.subject);
    return m ? (this.ticketById().get(Number(m[1])) ?? null) : null;
  }

  private loadFiles(ws: string, hash: string | null): void {
    const seq = ++this.filesSeq;
    this.filesError.set('');
    if (!hash) {
      this.files.set(null);
      return;
    }
    const hit = this.cache.get(hash);
    if (hit) {
      this.files.set(hit);
      return;
    }
    this.files.set(null);
    this.filesSlow.set(false);
    setTimeout(() => {
      if (this.alive && seq === this.filesSeq) this.filesSlow.set(true);
    }, SLOW_MS);
    this.api
      .gitCommitFiles(ws, hash)
      .then((fs) => {
        const views = fs.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) }));
        this.cache.set(hash, views);
        if (this.alive && seq === this.filesSeq) this.files.set(views);
      })
      .catch((e: unknown) => {
        if (this.alive && seq === this.filesSeq) this.filesError.set(e instanceof Error ? e.message : String(e));
      });
  }

  /** Esc closes an open right-click menu first; otherwise the screen, unless something inside handled it. */
  protected onEscape(e: Event): void {
    if (this.svc.newBranch()) {
      e.preventDefault();
      e.stopPropagation();
      this.svc.newBranch.set(null);
      return;
    }
    if (this.menu()) {
      e.preventDefault();
      e.stopPropagation();
      this.menu.set(null);
      return;
    }
    if (this.openPath() && !e.defaultPrevented) {
      e.preventDefault();
      e.stopPropagation();
      this.closeFile();
      return;
    }
    if (!e.defaultPrevented) this.closed.emit();
  }

  private scrollTo(hash: string): void {
    // After the render: while narrow, History may be hidden until then.
    afterNextRender(() => {
      const el = this.host.nativeElement.querySelector<HTMLElement>(`.crow[data-hash="${hash}"]`);
      el?.scrollIntoView?.({ block: 'nearest' });
    }, { injector: this.injector });
  }
}
