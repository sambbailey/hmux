import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type BranchDto, type GitStatusDto, type GraphCommitDto, type GraphDto, type TicketDto } from '../api.service';
import { FileDiffsComponent } from '../board/file-diffs.component';
import { FileView, fileRows } from '../board/file-rows';
import { stateLabel } from '../board/ticket-drawer.component';
import { GitPanelComponent } from '../git-panel.component';
import { ago } from '../notifications.service';
import { GraphSeg, laneColor, layoutGraph, reachable } from '../git-graph';
import { GitViewService } from './git-view.service';

/** Commits per page of history. */
export const GRAPH_PAGE = 400;
/** Background fetch while the Git view is open. */
const FETCH_MS = 5 * 60_000;
const POLL_MS = 30_000;
const RH = 32;
const MID = RH / 2;
const LW = 14;
const PAD = 10;
/** Pseudo-commit for the main checkout's uncommitted changes. */
const WORKING = 'working-tree';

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

function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  return ((parts[0]?.[0] ?? '') + (parts.length > 1 ? parts[parts.length - 1][0] : '')).toUpperCase() || '?';
}

/**
 * Git, as its own view beside the board: every branch (ticket branches named
 * by their ticket), a lane graph of the history, and the picked commit's
 * files with inline diffs. The Changes tab is the main checkout's commit and
 * push panel.
 */
@Component({
  selector: 'hmx-git-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FileDiffsComponent, GitPanelComponent],
  host: {
    '(window:focus)': 'reload()',
    '[class.changes]': "svc.tab() === 'changes'",
  },
  template: `
    @if (svc.tab() === 'history') {
      <nav class="branches" aria-label="Branches">
        @if (graph(); as g) {
          <div class="sh">Local</div>
          @for (b of localBranches(); track b.name) {
            @if (deleting() === b.name) {
              <div class="bconfirm" role="group" [attr.aria-label]="'Delete ' + b.name">
                <div class="bq">Delete <span class="mono">{{ b.name }}</span>?</div>
                @if (b.ahead) {
                  <div class="bw">{{ b.ahead }} {{ b.ahead === 1 ? 'commit is' : 'commits are' }} not on {{ g.defaultBranch ?? 'the default branch' }}.</div>
                }
                <div class="bacts">
                  <button type="button" class="bbtn danger" [disabled]="busyDelete()" (click)="deleteBranch(b)">{{ busyDelete() ? 'Deleting…' : 'Delete' }}</button>
                  <button type="button" class="bbtn" (click)="deleting.set(null)">Cancel</button>
                </div>
              </div>
            } @else {
              <div class="brw">
                <button type="button" class="br" [class.on]="selectedBranch() === b.name" [title]="b.name" (click)="pickBranch(b)">
                  <span class="bdot" [style.background]="branchColor(b)"></span>
                  <span class="bn mono">{{ b.name }}</span>
                  @if (b.current) { <span class="cur">HEAD</span> }
                  <span class="bc mono">{{ counts(b) }}</span>
                </button>
                @if (!b.current && b.name !== g.defaultBranch) {
                  <button type="button" class="bdel" [attr.aria-label]="'Delete branch ' + b.name" title="Delete branch" (click)="askDelete(b)">
                    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" aria-hidden="true"><path d="M2 3h8M4.5 3V2h3v1M3 3l.5 7h5L9 3"/></svg>
                  </button>
                }
              </div>
            }
          }
          @if (deleted(); as d) {
            <div class="btoast" role="status">
              <span>Deleted <span class="mono">{{ d.name }}</span>.</span>
              <button type="button" class="bbtn" (click)="restoreBranch()">Undo</button>
            </div>
          }
          @if (ticketBranches().length) {
            <div class="sh">Tickets</div>
            @for (tb of ticketBranches(); track tb.b.name) {
              <button type="button" class="br" [class.on]="selectedBranch() === tb.b.name" [title]="tb.b.name + ' · ' + tb.t.title" (click)="pickBranch(tb.b)">
                <span class="bdot" [style.background]="branchColor(tb.b)"></span>
                <span class="bn mono">T-{{ tb.t.id }}</span>
                <span class="bs">{{ state(tb.t) }}</span>
                <span class="bc mono">{{ counts(tb.b) }}</span>
              </button>
            }
          }
          @if (remoteBranches().length) {
            <div class="sh">Remote</div>
            @for (b of remoteBranches(); track b.name) {
              <button type="button" class="br" [class.on]="selectedBranch() === b.name" [title]="b.name" (click)="pickBranch(b)">
                <span class="bdot ring"></span>
                <span class="bn mono">{{ b.name }}</span>
              </button>
            }
          }
          @if (g.tags.length) {
            <div class="sh">Tags</div>
            @for (t of g.tags.slice(0, 8); track t.name) {
              <button type="button" class="br" [title]="t.name" (click)="pick(t.hash)">
                <span class="bn mono muted">{{ t.name }}</span>
                <span class="bc mono">{{ when(t.timeSecs) }}</span>
              </button>
            }
          }
        }
      </nav>
    }
    <section class="main">
      <div class="head">
        <div class="vt" role="tablist" aria-label="Git">
          <button type="button" role="tab" [class.on]="svc.tab() === 'history'" [attr.aria-selected]="svc.tab() === 'history'" (click)="svc.tab.set('history')">History</button>
          <button type="button" role="tab" [class.on]="svc.tab() === 'changes'" [attr.aria-selected]="svc.tab() === 'changes'" (click)="svc.tab.set('changes')">
            Changes @if (dirty()) { <span class="mono muted">{{ dirty() }}</span> }
          </button>
        </div>
        <span class="spacer"></span>
        @if (svc.tab() === 'history') {
          <div class="seg" role="group" aria-label="Which commits">
            <button type="button" [class.on]="scope() === 'all'" [attr.aria-pressed]="scope() === 'all'" (click)="scope.set('all')">All branches</button>
            <button type="button" [class.on]="scope() === 'head'" [attr.aria-pressed]="scope() === 'head'" [title]="status()?.branch ? 'Only ' + status()!.branch + ' and its history' : 'Only the current branch'" (click)="scope.set('head')">Current</button>
          </div>
        }
        <button type="button" class="close" aria-label="Close Git" title="Close (Esc)" (click)="closed.emit()">
          <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18" /></svg>
        </button>
      </div>
      @if (svc.tab() === 'history') {
        @if (error(); as e) {
          <div class="error" role="alert">{{ e }}</div>
        }
        @if (!loaded()) {
          <div class="empty">Loading…</div>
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
                <span class="refs">
                  @for (ref of r.c.refs; track ref) {
                    <span class="ref mono" [class.remote]="isRemote(ref)" [style.--c]="refColor(ref, r)" [title]="ref">{{ refLabel(ref) }}</span>
                  }
                  @for (t of r.c.tags; track t) {
                    <span class="ref tag mono">{{ t }}</span>
                  }
                </span>
                <span class="subj">{{ r.c.subject }}</span>
                <span class="tk mono">{{ r.ticket ? 'T-' + r.ticket.id : '' }}</span>
                @if (r.working) {
                  <span class="av ghost"></span>
                } @else {
                  <span class="av" [title]="r.c.author">{{ initials(r.c.author) }}</span>
                }
                <span class="sha mono">{{ r.working ? dirty() + ' files' : r.c.short }}</span>
                <span class="when mono">{{ r.working ? 'now' : when(r.c.timeSecs) }}</span>
              </div>
            }
            @if (graph()?.more) {
              <div class="more">
                Showing the newest {{ limit() }} commits.
                <button type="button" class="btn" (click)="loadMore()">Show more</button>
              </div>
            }
          </div>
        }
      } @else {
        <hmx-git-panel [workspaceId]="workspaceId()" [embedded]="true" [autoPush]="svc.autoPush()" (close)="closed.emit()" (changed)="onChanged()" (openTicket)="openTicket.emit($event)" />
      }
    </section>
    @if (svc.tab() === 'history') {
      <aside class="detail" aria-label="Commit">
        @if (selectedCommit(); as c) {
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
        } @else if (loaded() && graph()) {
          <div class="empty">Pick a commit to see its changes.</div>
        }
      </aside>
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 21; display: grid; grid-template-columns: 220px minmax(0, 1fr) min(440px, 34%); background: var(--pane-bg); outline: none; }
    :host(.changes) { grid-template-columns: minmax(0, 1fr); }
    button { font: inherit; color: inherit; cursor: default; }
    :is(button, [tabindex]):focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--mono, ui-monospace, monospace); }
    .muted { color: var(--text-3); }
    .pad { padding: 8px; }
    .empty { padding: 24px 20px; color: var(--text-3); }
    .error { padding: 8px 20px; color: var(--danger); white-space: pre-wrap; overflow-wrap: anywhere; }

    .branches { border-right: 1px solid var(--hairline); padding: 10px 8px; overflow: auto; display: flex; flex-direction: column; gap: 1px; }
    .sh { padding: 14px 10px 6px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .sh:first-child { padding-top: 4px; }
    .br { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .br:hover { background: var(--hover); color: var(--text); }
    .brw { position: relative; display: flex; flex-direction: column; }
    .bdel { position: absolute; right: 4px; top: 50%; transform: translateY(-50%); display: none; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 5px; background: var(--hover); color: var(--text-3); }
    .brw:hover .bdel, .bdel:focus-visible { display: grid; }
    .brw:hover .bc { visibility: hidden; }
    .bdel:hover { color: var(--danger); background: var(--selected); }
    .bconfirm { margin: 2px 0; padding: 8px 10px; border-radius: 8px; background: var(--surface); border: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); display: flex; flex-direction: column; gap: 6px; }
    .bq { color: var(--text); overflow-wrap: anywhere; }
    .bw { color: var(--text-3); }
    .bacts { display: flex; gap: 6px; }
    .bbtn { min-height: 24px; padding: 0 9px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); }
    .bbtn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .bbtn.danger { border-color: color-mix(in srgb, var(--danger) 50%, transparent); color: var(--danger); }
    .btoast { display: flex; align-items: center; gap: 8px; margin: 6px 0 2px; padding: 6px 10px; border-radius: 8px; background: var(--surface); color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .btoast span { flex: 1; min-width: 0; overflow-wrap: anywhere; }
    .br.on { background: var(--selected); color: var(--text); }
    .bdot { flex: none; width: 7px; height: 7px; border-radius: 50%; }
    .bdot.ring { background: transparent; border: 1.5px solid var(--text-3); box-sizing: border-box; }
    .bn { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(12px * var(--text-scale, 1)); }
    .bs { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .cur { font-size: calc(10px * var(--text-scale, 1)); color: var(--text-3); border: 1px solid var(--hairline); border-radius: 4px; padding: 0 4px; }
    .bc { margin-left: auto; flex: none; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); }

    .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
    .head { flex: none; display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 12px 0 16px; border-bottom: 1px solid var(--hairline); }
    .spacer { flex: 1; }
    .vt { display: flex; gap: 2px; align-self: stretch; }
    .vt button { padding: 0 10px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--text-3); }
    .vt button:hover { color: var(--text); }
    .vt button.on { color: var(--text); border-bottom-color: var(--text-2); }
    .seg { display: flex; padding: 2px; border-radius: 8px; background: var(--hover); }
    .seg button { padding: 3px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); max-width: 180px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .seg button.on { background: var(--pane-bg); color: var(--text); }
    .close { display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .close:hover { background: var(--hover); color: var(--text); }
    .btn { min-height: 26px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .btn:hover { background: var(--hover); color: var(--text); }

    .log { flex: 1; min-height: 0; overflow: auto; padding: 4px 0 24px; outline: none; }
    .crow { height: 32px; display: flex; align-items: center; gap: 10px; padding-right: 16px; color: var(--text); font-size: calc(13px * var(--text-scale, 1)); }
    .crow:hover { background: var(--hover); }
    .crow.sel { background: var(--selected); }
    .crow.merge .subj { color: var(--text-3); }
    .crow.working .subj { color: var(--text-2); font-style: italic; }
    .g { flex: none; overflow: visible; }
    .refs { display: flex; gap: 4px; flex: none; max-width: 40%; overflow: hidden; }
    .ref { --c: var(--text-2); font-size: calc(10.5px * var(--text-scale, 1)); line-height: 18px; padding: 0 6px; border-radius: 4px; white-space: nowrap; max-width: 160px; overflow: hidden; text-overflow: ellipsis; color: var(--c); background: color-mix(in srgb, var(--c) 14%, transparent); }
    .ref.remote { background: transparent; border: 1px solid var(--hairline); color: var(--text-3); line-height: 16px; }
    .ref.tag { color: var(--text-2); background: var(--hover); }
    .subj { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .tk { flex: none; width: 44px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .av { flex: none; width: 20px; height: 20px; border-radius: 50%; background: var(--hover); color: var(--text-2); font-size: 9px; font-weight: 600; display: grid; place-items: center; }
    .av.ghost { background: transparent; }
    .sha { flex: none; width: 60px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .when { flex: none; width: 34px; text-align: right; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .more { display: flex; align-items: center; gap: 12px; padding: 12px 20px; color: var(--text-3); }

    .detail { border-left: 1px solid var(--hairline); background: var(--sidebar-bg); display: flex; flex-direction: column; min-height: 0; overflow: auto; }
    .dh { padding: 20px 22px 16px; display: flex; flex-direction: column; gap: 12px; border-bottom: 1px solid var(--hairline); }
    .dh .refs { max-width: none; flex-wrap: wrap; }
    .dt { margin: 0; font-size: calc(17px * var(--text-scale, 1)); font-weight: 600; line-height: 1.35; color: var(--text); overflow-wrap: anywhere; }
    .kv { display: grid; grid-template-columns: 72px minmax(0, 1fr); row-gap: 6px; margin: 0; font-size: calc(12px * var(--text-scale, 1)); }
    .kv dt { color: var(--text-3); }
    .kv dd { margin: 0; color: var(--text-2); display: flex; gap: 8px; flex-wrap: wrap; }
    .plink { padding: 0; border: 0; background: none; color: var(--text-2); text-decoration: underline; text-decoration-color: var(--hairline); text-underline-offset: 3px; font-family: inherit; }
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
  /** A commit or push happened in the Changes tab. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);

  protected readonly loaded = signal(false);
  protected readonly graph = signal<GraphDto | null>(null);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly tickets = signal<TicketDto[]>([]);
  protected readonly error = signal('');
  protected readonly limit = signal(GRAPH_PAGE);
  protected readonly scope = signal<'all' | 'head'>('all');
  protected readonly selected = signal<string | null>(null);
  protected readonly selectedBranch = signal<string | null>(null);
  protected readonly files = signal<FileView[] | null>(null);
  protected readonly filesError = signal('');

  protected readonly dirty = computed(() => this.status()?.files.length ?? 0);
  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));
  private readonly ticketById = computed(() => new Map(this.tickets().map((t) => [t.id, t])));
  private readonly headHash = computed(() => this.graph()?.commits.find((c) => c.head)?.hash ?? null);

  /** Commits in view: all, or those reachable from HEAD; plus the working tree on top when dirty. */
  private readonly commits = computed<GraphCommitDto[]>(() => {
    const g = this.graph();
    if (!g) return [];
    let list = g.commits;
    const head = this.headHash();
    if (this.scope() === 'head' && head) {
      const keep = reachable(list, head);
      list = list.filter((c) => keep.has(c.hash));
    }
    if (this.dirty() && head) {
      const w: GraphCommitDto = { hash: WORKING, short: '', parents: [head], subject: 'Uncommitted changes', author: '', timeSecs: 0, refs: [], tags: [], head: false };
      list = [w, ...list];
    }
    return list;
  });

  private readonly layout = computed(() => {
    const g = this.graph();
    const list = this.commits();
    const mainTip = g?.branches.find((b) => !b.remote && b.name === g.defaultBranch)?.hash ?? null;
    // Uncommitted work on the default branch sits at the top of its lane.
    const seed = this.dirty() && mainTip && mainTip === this.headHash() ? WORKING : mainTip;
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
      const c = this.selectedCommit();
      const ws = this.workspaceId();
      untracked(() => this.loadFiles(ws, c?.hash ?? null));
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
    ])
      .then(([g, s, t]) => {
        if (!this.alive || seq !== this.seq) return;
        this.graph.set(g);
        this.status.set(s);
        this.tickets.set(t);
        this.error.set('');
        const sel = this.selected();
        if (!sel || !g?.commits.some((c) => c.hash === sel) && sel !== WORKING) {
          this.selected.set(g?.commits.find((c) => c.head)?.hash ?? g?.commits[0]?.hash ?? null);
        }
      })
      .catch((e: unknown) => {
        if (this.alive && seq === this.seq) this.error.set(e instanceof Error ? e.message : String(e));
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
    if (hash === WORKING) {
      this.svc.tab.set('changes');
      return;
    }
    this.selectedBranch.set(null);
    this.selected.set(hash);
    this.scrollTo(hash);
  }

  protected pickBranch(b: BranchDto): void {
    this.selected.set(b.hash);
    this.selectedBranch.set(b.name);
    if (this.scope() === 'head' && !this.rows().some((r) => r.c.hash === b.hash)) this.scope.set('all');
    this.scrollTo(b.hash);
  }

  protected onLogKey(e: KeyboardEvent): void {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const rows = this.rows().filter((r) => !r.working);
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

  protected initials(name: string): string {
    return initials(name);
  }

  protected state(t: TicketDto): string {
    return stateLabel(t.state);
  }

  /** Branch whose delete is being confirmed. */
  protected readonly deleting = signal<string | null>(null);
  protected readonly busyDelete = signal(false);
  /** Last deleted branch, for Undo. */
  protected readonly deleted = signal<{ name: string; hash: string } | null>(null);

  protected askDelete(b: BranchDto): void {
    this.deleted.set(null);
    this.deleting.set(b.name);
  }

  protected async deleteBranch(b: BranchDto): Promise<void> {
    const ws = this.workspaceId();
    this.busyDelete.set(true);
    this.error.set('');
    try {
      const hash = await this.api.gitDeleteBranch(ws, b.name);
      if (!this.alive) return;
      if (this.selectedBranch() === b.name) this.selectedBranch.set(null);
      this.deleted.set({ name: b.name, hash });
      this.deleting.set(null);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      if (this.alive) this.busyDelete.set(false);
    }
  }

  protected async restoreBranch(): Promise<void> {
    const d = this.deleted();
    if (!d) return;
    this.error.set('');
    try {
      await this.api.gitRestoreBranch(this.workspaceId(), d.name, d.hash);
      if (!this.alive) return;
      this.deleted.set(null);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(e instanceof Error ? e.message : String(e));
    }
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

  private scrollTo(hash: string): void {
    queueMicrotask(() => {
      const el = this.host.nativeElement.querySelector<HTMLElement>(`.crow[data-hash="${hash}"]`);
      el?.scrollIntoView?.({ block: 'nearest' });
    });
  }
}
