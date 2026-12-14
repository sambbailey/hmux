import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type BranchDto, type GitStatusDto, type GraphCommitDto, type GraphDto, type MergePreviewDto, type TicketDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { FileDiffsComponent } from '../board/file-diffs.component';
import { FileView, fileRows } from '../board/file-rows';
import { stateLabel } from '../board/ticket-drawer.component';
import { ago } from '../notifications.service';
import { GraphSeg, laneColor, layoutGraph } from '../git-graph';
import { GitBarComponent } from './git-bar.component';
import { GitChangesComponent } from './git-changes.component';
import { GitStripComponent } from './git-strip.component';
import { GitViewService } from './git-view.service';

/** Commits per page of history. */
export const GRAPH_PAGE = 400;
/** Background fetch while the Git view is open. */
const FETCH_MS = 5 * 60_000;
/** The branch filter shows only past this many branches. */
const FILTER_AT = 12;
const POLL_MS = 30_000;
const RH = 32;
const MID = RH / 2;
const LW = 14;
const PAD = 10;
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
  imports: [FileDiffsComponent, ConfirmDialogComponent, GitBarComponent, GitChangesComponent, GitStripComponent],
  host: {
    '(window:focus)': 'reload()',
    '(window:click)': 'menu.set(null)',
    '(window:keydown.escape)': 'menu.set(null)',
    '(keydown.escape)': 'onEscape($event)',
  },
  template: `
    <hmx-git-bar [workspaceId]="workspaceId()" [status]="status()" [autoPush]="svc.autoPush()" (closed)="closed.emit()" (changed)="onChanged()" />
    <nav class="branches" aria-label="Branches">
      @if (graph(); as g) {
        @if (showFilter()) {
          <div class="bfilter">
            <input type="search" class="bfin" placeholder="Filter branches" aria-label="Filter branches" autocomplete="off" spellcheck="false" [value]="filter()" (input)="filter.set($any($event.target).value)" (keydown.escape)="clearFilter($event)" />
            @if (filtering()) { <span class="bfc mono" role="status">{{ filterCount() }} {{ filterCount() === 1 ? 'match' : 'matches' }}</span> }
          </div>
        }
        @if (mergeConflicts(); as files) {
          <div class="bmerge" role="alert">
            <strong>Merge has conflicts</strong>
            <ul class="mono">
              @for (f of files; track f) { <li>{{ f }}</li> }
            </ul>
            <span class="muted">Resolve them in the working tree, or abort to go back.</span>
            <button type="button" class="bbtn danger" [disabled]="busyMerge()" (click)="abortMerge()">Abort merge</button>
          </div>
        }
        @if (filtering() && !filterCount()) { <div class="bnone">No matches</div> }
        @if (shownLocal().length || shownTickets().length) { <div class="sh">Local</div> }
        @for (b of shownLocal(); track b.name) {
          <div class="brw">
            @if (renaming() === b.name) {
              <input type="text" class="bren-in mono" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="b.name" (keydown.enter)="commitRename(b, $any($event.target).value)" (keydown.escape)="cancelRename($event)" (blur)="cancelRename()" />
            } @else {
              <button type="button" class="br" [class.on]="selectedBranch() === b.name" [class.picked]="picked().has(b.name)" [title]="b.name" (click)="onBranchClick(b, $event)" (contextmenu)="onBranchContext(b, $event)">
                <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="branchColor(b)" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
                <span class="bn">{{ b.name }}</span>
                @if (b.current) { <span class="cur">HEAD</span> }
                @if (mergeBadge(b); as mb) { <span class="mbadge" [class.merged]="mb === 'merged'" [title]="mergeTip(b)">{{ mb }}</span> }
                <span class="bc mono">{{ counts(b) }}</span>
              </button>
            }
          </div>
          @if (b.current && creating()) {
            <div class="brw">
              <input type="text" class="bnew-in bren-in mono" aria-label="New branch name" placeholder="New branch name" spellcheck="false" autocomplete="off" (keydown.enter)="commitNewBranch($any($event.target).value)" (keydown.escape)="cancelNewBranch($event)" (blur)="cancelNewBranch()" />
            </div>
          }
        }
        @for (tb of shownTickets(); track tb.b.name) {
          <div class="brw">
            @if (renaming() === tb.b.name) {
              <input type="text" class="bren-in mono" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="tb.b.name" (keydown.enter)="commitRename(tb.b, $any($event.target).value)" (keydown.escape)="cancelRename($event)" (blur)="cancelRename()" />
            } @else {
            <button type="button" class="br" [class.on]="selectedBranch() === tb.b.name" [class.picked]="picked().has(tb.b.name)" [title]="tb.b.name + ' · ' + tb.t.title" (click)="onBranchClick(tb.b, $event)" (contextmenu)="onBranchContext(tb.b, $event)">
              <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="branchColor(tb.b)" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
              <span class="bn">T-{{ tb.t.id }}</span>
              <span class="bs">{{ state(tb.t) }}</span>
              @if (tb.b.current) { <span class="cur">HEAD</span> }
              @if (mergeBadge(tb.b); as mb) { <span class="mbadge" [class.merged]="mb === 'merged'" [title]="mergeTip(tb.b)">{{ mb }}</span> }
              <span class="bc mono">{{ counts(tb.b) }}</span>
            </button>
            }
          </div>
        }
        @if (shownRemote().length) {
          <div class="sh">Origin</div>
          @for (b of shownRemote(); track b.name) {
            <div class="brw">
              <button type="button" class="br" [class.on]="selectedBranch() === b.name" [title]="b.name" (click)="pickBranch(b)" (contextmenu)="onRemoteContext(b, $event)">
                <svg class="bg" width="12" height="12" viewBox="0 0 16 16" fill="none" [attr.stroke]="'var(--text-3)'" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
                <span class="bn">{{ b.name }}</span>
              </button>
            </div>
          }
        }
      }
    </nav>
    @if (mergePlan(); as m) {
      <hmx-confirm-dialog [title]="'Merge ' + m.source + ' into ' + m.target + '?'" [body]="mergeBody(m)" [items]="[{ label: m.source + ' → ' + m.target, note: m.commits + (m.commits === 1 ? ' commit' : ' commits') }]" confirmLabel="Merge" (confirmed)="confirmMerge()" (cancelled)="mergePlan.set(null)" />
    }
    @if (confirming(); as c) {
      <hmx-confirm-dialog [title]="confirmTitle()" [body]="confirmBody()" [items]="c" [confirmLabel]="pendingRemote ? 'Delete from remote' : 'Delete'" [danger]="true" (confirmed)="confirmDelete()" (cancelled)="confirming.set(null)" />
    }
    <section class="main" aria-label="History">
      @if (!loaded()) {
        <div class="empty">Loading…</div>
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
              (click)="pick(r.c.hash)"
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
              <span class="tk mono">{{ r.ticket ? 'T-' + r.ticket.id : '' }}</span>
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
    <aside class="detail" [attr.aria-label]="selected() === WORKING ? 'Uncommitted changes' : 'Commit'">
      @if (selected() === WORKING && graph()) {
        <hmx-git-changes [workspaceId]="workspaceId()" (changed)="onChanged()" (openTicket)="openTicket.emit($event)" />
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
              <dd class="mono">
                @for (p of c.parents; track p) {
                  <button type="button" class="plink" [title]="p" (click)="pick(p)">{{ p.slice(0, 7) }}</button>
                }
              </dd>
            }
            <dt>Author</dt>
            <dd>{{ c.author }} · {{ when(c.timeSecs) }} ago</dd>
            @if (files(); as fs) {
              <dt>Changes</dt>
              <dd class="mono">{{ fs.length }} {{ fs.length === 1 ? 'file' : 'files' }}</dd>
            }
          </dl>
          @if (selectedRow()?.ticket; as t) {
            <button type="button" class="tchip" (click)="openTicket.emit(t.id)">
              <span class="mono muted">T-{{ t.id }}</span>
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
              <hmx-file-diffs [files]="fs" />
            } @else {
              <div class="muted pad">No file changes.</div>
            }
          } @else {
            <div class="muted pad">Loading…</div>
          }
        </div>
      }
    </aside>
    <hmx-git-strip />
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

    .branches { background: var(--nav-bg); padding: 8px 6px; overflow: auto; display: flex; flex-direction: column; gap: 1px; }
    .sh { padding: 10px 8px 4px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .sh:first-child, .bfilter + .sh { padding-top: 4px; }
    .brw { position: relative; display: flex; align-items: center; }
    .br { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .br:hover { background: var(--hover-strong); }
    .br.on, .br.picked { background: var(--selected); color: var(--text); }
    .br.picked { background: var(--row-active); }
    .bmenu { position: fixed; z-index: 50; min-width: 200px; padding: 4px; }
    .mi { display: flex; align-items: center; width: 100%; min-height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .mi:hover { background: var(--hover-strong); color: var(--text); }
    .mi.danger { color: var(--danger); }
    .msep { height: 1px; margin: 4px 6px; background: var(--hairline); }
    .bren-in { flex: 1; min-width: 0; height: 26px; margin: 0 2px; padding: 0 8px; border: 1px solid var(--focus-border); border-radius: 6px; background: var(--input-bg); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .bbtn { min-height: 24px; padding: 0 9px; border: 1px solid var(--border); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .bbtn:hover:not(:disabled) { background: var(--button-hover); color: var(--text); }
    .bbtn.danger { border-color: var(--danger-line); color: var(--danger); }
    .bg { flex: none; }
    .bn { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .bn + :is(.cur, .mbadge, .bc) { margin-left: auto; }
    .bs { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .cur { font-size: calc(10.5px * var(--text-scale, 1)); color: var(--text-3); }
    .bfilter { position: relative; display: flex; align-items: center; margin: 0 2px 4px; }
    .bfin { flex: 1; min-width: 0; height: 26px; padding: 0 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--input-bg); color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); }
    .bfin:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .bfc { position: absolute; right: 24px; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); pointer-events: none; }
    .bmerge { display: flex; flex-direction: column; gap: 6px; margin: 2px 2px 8px; padding: 8px 10px; border: 1px solid var(--danger-line); border-radius: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .bmerge ul { margin: 0; padding: 0 0 0 14px; overflow-wrap: anywhere; font-size: calc(11.5px * var(--text-scale, 1)); }
    .bmerge .bbtn { align-self: flex-start; }
    .bnone { padding: 8px 10px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .mbadge { flex: none; font-size: calc(10.5px * var(--text-scale, 1)); line-height: 16px; padding: 0 6px; border: 1px solid var(--border); border-radius: 8px; color: var(--text-3); }
    .mbadge.merged { color: var(--st-done); }
    .bc { margin-left: auto; flex: none; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); }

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
    .plink { padding: 0; border: 0; background: none; color: var(--text-2); text-decoration: underline; text-decoration-color: var(--border); text-underline-offset: 3px; font-family: inherit; }
    .plink:hover { color: var(--text); }
    .tchip { display: flex; align-items: center; gap: 10px; padding: 9px 12px; border: 0; border-radius: 8px; background: var(--hover); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .tchip:hover { background: var(--selected); }
    .tt { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
    .files { padding: 12px 14px 24px; }
  `,
})
export class GitViewComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Bump to reload (after a commit or push elsewhere). */
  readonly refresh = input(0);
  readonly closed = output<void>();
  readonly openTicket = output<number>();
  /** A commit, push or branch change happened here. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly loaded = signal(false);
  protected readonly graph = signal<GraphDto | null>(null);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly tickets = signal<TicketDto[]>([]);
  protected readonly limit = signal(GRAPH_PAGE);
  protected readonly WORKING = WORKING;
  /** The picked row; the uncommitted work on open. */
  protected readonly selected = signal<string | null>(WORKING);
  protected readonly selectedBranch = signal<string | null>(null);
  protected readonly files = signal<FileView[] | null>(null);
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

  protected readonly localBranches = computed(() => {
    const g = this.graph();
    if (!g) return [];
    const byTicket = this.ticketByBranch();
    return g.branches
      .filter((b) => !b.remote && !byTicket.has(b.name))
      .sort((a, b) => Number(b.name === g.defaultBranch) - Number(a.name === g.defaultBranch) || Number(b.current) - Number(a.current) || b.timeSecs - a.timeSecs);
  });
  protected readonly ticketBranches = computed(() => {
    const byTicket = this.ticketByBranch();
    return (this.graph()?.branches ?? [])
      .filter((b) => !b.remote && byTicket.has(b.name))
      .map((b) => ({ b, t: byTicket.get(b.name)! }))
      .sort((a, b) => b.t.id - a.t.id);
  });
  protected readonly remoteBranches = computed(() => (this.graph()?.branches ?? []).filter((b) => b.remote));

  /** Sidebar filter text. */
  protected readonly filter = signal('');
  /** The filter box shows only with many branches. */
  protected readonly showFilter = computed(() => this.localBranches().length + this.ticketBranches().length + this.remoteBranches().length > FILTER_AT);
  private readonly needle = computed(() => this.filter().trim().toLowerCase());
  protected readonly filtering = computed(() => !!this.needle());
  protected readonly shownLocal = computed(() => this.localBranches().filter((b) => this.hit(b.name)));
  protected readonly shownTickets = computed(() => this.ticketBranches().filter(({ b, t }) => this.hit(b.name, `t-${t.id}`, t.title)));
  protected readonly shownRemote = computed(() => this.remoteBranches().filter((b) => this.hit(b.name)));
  protected readonly filterCount = computed(() => this.shownLocal().length + this.shownTickets().length + this.shownRemote().length);

  /** True with no filter, or when any of the texts contains it (case-insensitive). */
  private hit(...texts: string[]): boolean {
    const n = this.needle();
    return !n || texts.some((t) => t.toLowerCase().includes(n));
  }

  protected clearFilter(e: Event): void {
    if (!this.filter()) return;
    e.stopPropagation();
    this.filter.set('');
    (e.target as HTMLInputElement).value = '';
  }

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
      const hash = this.selectedCommit()?.hash ?? null;
      const ws = this.workspaceId();
      untracked(() => this.loadFiles(ws, hash));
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
        if (sel !== WORKING && !g?.commits.some((c) => c.hash === sel)) this.selected.set(WORKING);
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

  protected pick(hash: string): void {
    this.selectedBranch.set(null);
    this.selected.set(hash);
    this.scrollTo(hash);
  }

  protected pickBranch(b: BranchDto): void {
    this.selected.set(b.hash);
    this.selectedBranch.set(b.name);
    this.scrollTo(b.hash);
  }

  protected onLogKey(e: KeyboardEvent): void {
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

  protected state(t: TicketDto): string {
    return stateLabel(t.state);
  }

  protected readonly emptySet: ReadonlySet<string> = new Set();
  protected readonly busyDelete = signal(false);
  /** Ticked local branches (a set of names). */
  protected readonly picked = signal<ReadonlySet<string>>(this.emptySet);
  private anchor: string | null = null;
  /** Branches awaiting the confirm modal, as dialog rows. */
  protected readonly confirming = signal<{ label: string; note?: string }[] | null>(null);
  private pendingNames: string[] = [];
  /** The pending delete is of a remote branch (`git push --delete`). */
  protected pendingRemote = false;
  /** Last batch deleted, for Undo. */
  protected readonly deleted = signal<{ name: string; hash: string }[]>([]);

  /** Not the checked-out branch and not the default branch. */
  protected selectable(b: BranchDto): boolean {
    return !b.remote && !b.current && b.name !== this.graph()?.defaultBranch;
  }

  /** The open right-click menu: viewport position and its items. */
  protected readonly menu = signal<{ x: number; y: number; items: MenuItem[] } | null>(null);
  /** The inline "new branch from here" input is showing under the current branch. */
  protected readonly creating = signal(false);

  /** Plain click opens the branch; Ctrl/Cmd+click toggles it in the selection; Shift+click selects a range. */
  protected onBranchClick(b: BranchDto, e: MouseEvent): void {
    this.menu.set(null);
    if (!this.selectable(b) || !(e.ctrlKey || e.metaKey || e.shiftKey)) {
      this.picked.set(this.emptySet);
      this.anchor = null;
      this.pickBranch(b);
      return;
    }
    this.toggleSelect(b, e);
  }

  /** Ctrl/Cmd toggles a branch in the selection; Shift selects a range from the anchor. */
  private toggleSelect(b: BranchDto, e: MouseEvent): void {
    const order = [...this.shownLocal(), ...this.shownTickets().map((x) => x.b)].filter((x) => this.selectable(x)).map((x) => x.name);
    const next = new Set(this.picked());
    // The branch opened by a plain click is the implicit start of a new selection.
    const open = this.selectedBranch();
    if (!next.size && open && open !== b.name && order.includes(open)) {
      next.add(open);
      this.anchor ??= open;
    }
    if (e.shiftKey && this.anchor && order.includes(this.anchor)) {
      const [i, j] = [order.indexOf(this.anchor), order.indexOf(b.name)];
      if (!e.ctrlKey && !e.metaKey) next.clear();
      for (const n of order.slice(Math.min(i, j), Math.max(i, j) + 1)) next.add(n);
    } else {
      if (next.has(b.name)) next.delete(b.name);
      else next.add(b.name);
      this.anchor = b.name;
    }
    this.picked.set(next);
  }

  /** Right-click: act on the whole selection if the row is in it, else on just this row. */
  protected onBranchContext(b: BranchDto, e: MouseEvent): void {
    // macOS reports Ctrl+click as `contextmenu` (button 0) with no `click`: treat it as a toggle.
    if (e.ctrlKey && e.button === 0) {
      e.preventDefault();
      this.menu.set(null);
      if (this.selectable(b)) this.toggleSelect(b, e);
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (this.selectable(b) && !this.picked().has(b.name)) {
      this.picked.set(new Set([b.name]));
      this.anchor = b.name;
    }
    const n = this.picked().size;
    const items = this.selectable(b) && n > 1 ? [{ label: `Delete ${n} branches`, danger: true, run: () => this.deletePicked() }] : this.branchItems(b);
    this.menu.set(items.length ? { x: e.clientX, y: e.clientY, items } : null);
  }

  /** Menu for one local branch: switch, merge, rename and delete; new branch on the current one. */
  private branchItems(b: BranchDto): MenuItem[] {
    const isDefault = b.name === this.graph()?.defaultBranch;
    const rename = !isDefault ? [{ label: 'Rename', run: () => this.startRename(b) }] : [];
    if (b.current) return [{ label: 'New branch from here…', run: () => this.startNewBranch() }, ...rename];
    const s = this.status();
    const merge = s?.branch && !s.detached && !this.mergeConflicts() ? [{ label: `Merge into ${s.branch}…`, run: () => void this.requestMerge(b.name) }] : [];
    const del = this.selectable(b) ? [{ label: 'Delete', danger: true, run: () => this.deletePicked() }] : [];
    return [{ label: 'Switch to', run: () => void this.switchTo(b.name) }, ...merge, ...rename, ...del];
  }

  protected onRemoteContext(b: BranchDto, e: MouseEvent): void {
    e.preventDefault();
    e.stopPropagation();
    this.menu.set(this.remoteDeletable(b) ? { x: e.clientX, y: e.clientY, items: [{ label: 'Delete from remote', danger: true, run: () => this.requestDeleteRemote(b) }] } : null);
  }

  /** The HEAD commit row offers Undo commit when git says it can be taken back. */
  protected async onCommitContext(c: GraphCommitDto, e: MouseEvent): Promise<void> {
    e.preventDefault();
    e.stopPropagation();
    this.menu.set(null);
    if (!c.head) return;
    const [x, y] = [e.clientX, e.clientY];
    const last = await this.api.gitLastCommit(this.workspaceId()).catch(() => null);
    if (!this.alive || !last?.undoable || last.hash !== c.hash) return;
    this.menu.set({ x, y, items: [{ label: 'Undo commit', run: () => void this.undoCommit(c) }] });
  }

  protected runItem(it: MenuItem): void {
    this.menu.set(null);
    it.run();
  }

  protected deletePicked(): void {
    const names = [...this.picked()];
    this.requestDelete(names, names.some((n) => this.ticketByBranch().has(n)));
  }

  private async switchTo(name: string, create = false): Promise<void> {
    if (this.svc.busy()) return;
    this.clearErr();
    this.svc.busy.set('switch');
    let err = '';
    try {
      await this.api.gitSwitchBranch(this.workspaceId(), name, create);
      this.svc.undone.set(null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    } finally {
      this.svc.busy.set(null);
    }
    if (!this.alive) return;
    this.changed.emit();
    this.svc.tick.update((n) => n + 1);
    await this.reload();
    if (this.alive && err) this.svc.fail(err);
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

  protected startNewBranch(): void {
    this.clearErr();
    this.creating.set(true);
    queueMicrotask(() => this.host.nativeElement.querySelector<HTMLInputElement>('.bnew-in')?.focus());
  }

  protected cancelNewBranch(e?: Event): void {
    e?.stopPropagation();
    this.creating.set(false);
  }

  protected commitNewBranch(value: string): void {
    const name = value.trim();
    this.creating.set(false);
    if (name) void this.switchTo(name, true);
  }

  protected confirmTitle(): string {
    const n = this.pendingNames.length;
    if (this.pendingRemote) return `Delete ${this.pendingNames[0]} from the remote?`;
    return n === 1 ? `Delete branch ${this.pendingNames[0]}?` : `Delete ${n} branches?`;
  }

  protected confirmBody(): string {
    const base = this.graph()?.defaultBranch ?? 'the default branch';
    if (this.pendingRemote) return 'Runs git push --delete. Anyone using this branch on the remote loses it, and this cannot be undone here.';
    return this.pendingNames.some((n) => this.aheadOf(n) > 0)
      ? `Commits not on ${base} will be lost from these branches. You can undo right after.`
      : 'You can undo right after.';
  }

  private aheadOf(name: string): number {
    return this.graph()?.branches.find((b) => !b.remote && b.name === name)?.ahead ?? 0;
  }

  /** Delete now when it is one fully merged branch; otherwise ask first. `ask` always asks (ticket branches). */
  protected requestDelete(names: string[], ask = false): void {
    if (!names.length) return;
    const base = this.graph()?.defaultBranch ?? 'the default branch';
    if (!ask && names.length === 1 && this.aheadOf(names[0]) === 0) {
      void this.runDelete(names);
      return;
    }
    this.pendingRemote = false;
    this.pendingNames = names;
    this.confirming.set(
      names.map((n) => {
        const a = this.aheadOf(n);
        const notes = [a > 0 ? `${a} ${a === 1 ? 'commit' : 'commits'} not on ${base}` : '', this.ticketNote(n)].filter(Boolean);
        return notes.length ? { label: n, note: notes.join(' · ') } : { label: n };
      }),
    );
  }

  /** Warning for a ticket's branch while the ticket is still being worked. */
  private ticketNote(branch: string): string {
    const t = this.ticketByBranch().get(branch);
    return t && t.state !== 'done' ? `T-${t.id} is still ${stateLabel(t.state).toLowerCase()}. Deleting its branch loses the work on it.` : '';
  }

  /** Remote branches the UI offers to delete: never the default branch or the remote's HEAD. */
  protected remoteDeletable(b: BranchDto): boolean {
    const d = this.graph()?.defaultBranch;
    const rest = b.name.slice(b.name.indexOf('/') + 1);
    return b.remote && rest !== 'HEAD' && rest !== d;
  }

  protected requestDeleteRemote(b: BranchDto): void {
    if (!this.remoteDeletable(b)) return;
    this.pendingRemote = true;
    this.pendingNames = [b.name];
    this.confirming.set([{ label: b.name }]);
  }

  protected confirmDelete(): void {
    const names = this.pendingNames;
    this.confirming.set(null);
    void (this.pendingRemote ? this.runDeleteRemote(names[0]) : this.runDelete(names));
  }

  /** A new action starts: drop a stale error, but leave an ok note (Undo) alone. */
  /** The last refresh failed (a poll or a reload); shown in the pane, never in the strip. */
  protected readonly loadError = signal('');

  private clearErr(): void {
    if (this.svc.note()?.kind === 'err') this.svc.dismiss();
  }

  protected deletedLabel(): string {
    const d = this.deleted();
    return d.length === 1 ? d[0].name : `${d.length} branches`;
  }

  private async runDeleteRemote(name: string): Promise<void> {
    this.busyDelete.set(true);
    this.clearErr();
    let err = '';
    try {
      await this.api.gitDeleteRemoteBranch(this.workspaceId(), name);
      if (this.alive && this.selectedBranch() === name) this.selectedBranch.set(null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    await this.reload();
    // After the reload, which clears the error line on success.
    if (this.alive) {
      if (err) this.svc.fail(err);
      this.busyDelete.set(false);
    }
  }

  private async runDelete(names: string[]): Promise<void> {
    const ws = this.workspaceId();
    this.busyDelete.set(true);
    this.clearErr();
    try {
      const results = await this.api.gitDeleteBranches(ws, names);
      if (!this.alive) return;
      const ok = results.filter((r): r is typeof r & { hash: string } => !r.error && !!r.hash);
      const failed = results.filter((r) => r.error);
      const gone = new Set(ok.map((r) => r.name));
      if (gone.has(this.selectedBranch() ?? '')) this.selectedBranch.set(null);
      this.picked.update((p) => new Set([...p].filter((n) => !gone.has(n))));
      this.deleted.set(ok.map((r) => ({ name: r.name, hash: r.hash })));
      if (ok.length) this.changed.emit();
      await this.reload();
      if (!this.alive) return;
      if (failed.length) this.svc.fail(failed.map((r) => `${r.name}: ${r.error}`).join('\n'));
      else if (ok.length) this.svc.say(`Deleted ${this.deletedLabel()}.`, { label: 'Undo', run: () => void this.restoreBranches() });
    } catch (e) {
      if (this.alive) this.svc.fail(e instanceof Error ? e.message : String(e));
    } finally {
      if (this.alive) this.busyDelete.set(false);
    }
  }

  protected async restoreBranches(): Promise<void> {
    const list = this.deleted();
    if (!list.length) return;
    this.clearErr();
    const errors: string[] = [];
    for (const d of list) {
      try {
        await this.api.gitRestoreBranch(this.workspaceId(), d.name, d.hash);
      } catch (e) {
        errors.push(`${d.name}: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    if (!this.alive) return;
    this.deleted.set([]);
    this.changed.emit();
    await this.reload();
    if (this.alive && errors.length) this.svc.fail(errors.join('\n'));
  }

  /** Conflicted files of a merge in progress, else null. */
  protected readonly mergeConflicts = signal<string[] | null>(null);
  protected readonly mergePlan = signal<MergePreviewDto | null>(null);
  protected readonly busyMerge = signal(false);

  protected mergeBody(m: MergePreviewDto): string {
    if (!m.commits) return `${m.target} already has everything on ${m.source}.`;
    return m.fastForward ? `${m.target} moves forward to ${m.source}; no merge commit.` : `Creates a merge commit on ${m.target}.`;
  }

  protected async requestMerge(source: string): Promise<void> {
    this.clearErr();
    try {
      const plan = await this.api.gitMergePreview(this.workspaceId(), source);
      if (this.alive) this.mergePlan.set(plan);
    } catch (e) {
      if (this.alive) this.svc.fail(e instanceof Error ? e.message : String(e));
    }
  }

  protected async confirmMerge(): Promise<void> {
    const m = this.mergePlan();
    this.mergePlan.set(null);
    if (!m) return;
    this.busyMerge.set(true);
    this.clearErr();
    let err = '';
    try {
      const r = await this.api.gitMergeBranch(this.workspaceId(), m.source);
      if (this.alive) this.mergeConflicts.set(r.conflicts.length ? r.conflicts : null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.cache.clear();
    this.changed.emit();
    await this.reload();
    if (this.alive) {
      if (err) this.svc.fail(err);
      this.busyMerge.set(false);
    }
  }

  protected async abortMerge(): Promise<void> {
    this.busyMerge.set(true);
    this.clearErr();
    let err = '';
    try {
      await this.api.gitMergeAbort(this.workspaceId());
      if (this.alive) this.mergeConflicts.set(null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.cache.clear();
    this.changed.emit();
    await this.reload();
    if (this.alive) {
      if (err) this.svc.fail(err);
      this.busyMerge.set(false);
    }
  }

  /** The branch being renamed inline. */
  protected readonly renaming = signal<string | null>(null);

  protected startRename(b: BranchDto): void {
    this.clearErr();
    this.renaming.set(b.name);
    queueMicrotask(() => {
      const el = this.host.nativeElement.querySelector<HTMLInputElement>('.bren-in');
      el?.focus();
      el?.select();
    });
  }

  protected cancelRename(e?: Event): void {
    e?.stopPropagation();
    this.renaming.set(null);
  }

  protected async commitRename(b: BranchDto, value: string): Promise<void> {
    const name = value.trim();
    if (!name || name === b.name) {
      this.renaming.set(null);
      return;
    }
    this.renaming.set(null);
    this.clearErr();
    let err = '';
    try {
      await this.api.gitRenameBranch(this.workspaceId(), b.name, name);
      if (this.selectedBranch() === b.name) this.selectedBranch.set(name);
      this.picked.update((p) => new Set([...p].map((n) => (n === b.name ? name : n))));
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.changed.emit();
    await this.reload();
    if (this.alive && err) this.svc.fail(`Rename failed: ${err}`);
  }

  /** Local non-default branches: merged into the default branch (ahead 0) or not. */
  protected mergeBadge(b: BranchDto): 'merged' | 'unmerged' | null {
    const g = this.graph();
    if (!g?.defaultBranch || b.remote || b.name === g.defaultBranch) return null;
    return b.ahead === 0 ? 'merged' : 'unmerged';
  }

  protected mergeTip(b: BranchDto): string {
    const base = this.graph()?.defaultBranch ?? 'the default branch';
    return b.ahead === 0 ? `Merged: nothing on ${b.name} that is not on ${base}` : `${b.ahead} ${b.ahead === 1 ? 'commit' : 'commits'} not on ${base}`;
  }

  protected counts(b: BranchDto): string {
    return [b.ahead ? `↑${b.ahead}` : '', b.behind ? `↓${b.behind}` : ''].filter(Boolean).join(' ');
  }

  protected isRemote(ref: string): boolean {
    return !!this.graph()?.branches.some((b) => b.remote && b.name === ref);
  }

  /** `hmux/t-35-prefetch…` shows as `T-35` when it is a ticket's branch. */
  protected refLabel(ref: string): string {
    const t = this.ticketByBranch().get(ref);
    return t ? `T-${t.id}` : ref;
  }

  protected refColor(ref: string, r: LogRow | null): string {
    const b = this.graph()?.branches.find((x) => x.name === ref && !x.remote);
    return (b && this.tipColors().get(b.hash)) ?? r?.color ?? 'var(--text-2)';
  }

  protected branchColor(b: BranchDto): string {
    return this.tipColors().get(b.hash) ?? 'var(--text-3)';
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
    if (this.menu()) {
      e.preventDefault();
      e.stopPropagation();
      this.menu.set(null);
      return;
    }
    if (!e.defaultPrevented) this.closed.emit();
  }

  private scrollTo(hash: string): void {
    queueMicrotask(() => {
      const el = this.host.nativeElement.querySelector<HTMLElement>(`.crow[data-hash="${hash}"]`);
      el?.scrollIntoView?.({ block: 'nearest' });
    });
  }
}
