import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type BranchDto, type GitStatusDto, type GraphCommitDto, type GraphDto, type MergePreviewDto, type StashDto, type TicketDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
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
/** Tags shown before "Show all". */
const TAGS_COLLAPSED = 8;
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
  imports: [NgTemplateOutlet, FileDiffsComponent, GitPanelComponent, ConfirmDialogComponent],
  host: {
    '(window:focus)': 'reload()',
    '(window:click)': 'menu.set(null)',
    '(window:keydown.escape)': 'menu.set(null)',
    '[class.changes]': "svc.tab() === 'changes'",
  },
  template: `
    @if (svc.tab() === 'history') {
      <nav class="branches" aria-label="Branches">
        @if (graph(); as g) {
          <div class="bfilter">
            <input type="search" class="bfin" placeholder="Filter branches" aria-label="Filter branches" autocomplete="off" spellcheck="false" [value]="filter()" (input)="filter.set($any($event.target).value)" (keydown.escape)="clearFilter($event)" />
            @if (filtering()) { <span class="bfc mono" role="status">{{ filterCount() }} {{ filterCount() === 1 ? 'match' : 'matches' }}</span> }
          </div>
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
          @if (stashConflicts(); as sc) {
            <div class="bmerge" role="alert">
              <strong>Stash {{ sc.op }} has conflicts</strong>
              <ul class="mono">
                @for (f of sc.files; track f) { <li>{{ f }}</li> }
              </ul>
              <span class="muted">The stash was kept. Resolve the files in the working tree; drop the stash once done.</span>
              <button type="button" class="bbtn" (click)="stashConflicts.set(null)">Dismiss</button>
            </div>
          }
          @if (mergeSource(); as src) {
            <button type="button" class="bbtn bmergego" [disabled]="busyMerge() || !!mergeConflicts()" (click)="requestMerge(src)">Merge {{ src }} into {{ status()?.branch ?? 'current' }}…</button>
          }
          @if (filtering() && !filterCount()) { <div class="bnone">No matches</div> }
          @if (shownLocal().length) { <div class="sh">Local</div> }
          @for (b of shownLocal(); track b.name) {
            <div class="brw">
              @if (renaming() === b.name) {
                <input type="text" class="bren-in mono" aria-label="New branch name" spellcheck="false" autocomplete="off" [value]="b.name" (keydown.enter)="commitRename(b, $any($event.target).value)" (keydown.escape)="cancelRename($event)" (blur)="cancelRename()" />
              } @else {
                <button type="button" class="br" [class.on]="selectedBranch() === b.name" [class.picked]="picked().has(b.name)" [title]="b.name" (click)="onBranchClick(b, $event)" (contextmenu)="onBranchContext(b, $event)">
                  <span class="bdot" [style.background]="branchColor(b)"></span>
                  <span class="bn mono">{{ b.name }}</span>
                  @if (b.current) { <span class="cur">HEAD</span> }
                  @if (mergeBadge(b); as mb) { <span class="mbadge" [class.merged]="mb === 'merged'" [title]="mergeTip(b)">{{ mb }}</span> }
                  <span class="bc mono">{{ counts(b) }}</span>
                </button>
                @if (b.name !== g.defaultBranch) {
                  <button type="button" class="bren" [attr.aria-label]="'Rename branch ' + b.name" title="Rename branch" (click)="startRename(b)">
                    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7.5 2.5l2 2M2 10l.5-2.5L8 2l2 2-5.5 5.5z"/></svg>
                  </button>
                }
              }
              @if (selectable(b)) {
                <button type="button" class="bdel" [attr.aria-label]="'Delete branch ' + b.name" title="Delete branch" (click)="requestDelete([b.name])">
                  <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" aria-hidden="true"><path d="M2 3h8M4.5 3V2h3v1M3 3l.5 7h5L9 3"/></svg>
                </button>
              }
            </div>
          }
          @if (menu(); as m) {
            <div class="bmenu" role="menu" [style.left.px]="m.x" [style.top.px]="m.y" (click)="$event.stopPropagation()">
              <button type="button" role="menuitem" class="danger" [disabled]="busyDelete()" (click)="deletePicked()">{{ m.count === 1 ? 'Delete branch' : 'Delete ' + m.count + ' branches' }}</button>
            </div>
          }
          @if (deleted().length) {
            <div class="btoast" role="status">
              <span>Deleted <span class="mono">{{ deletedLabel() }}</span>.</span>
              <button type="button" class="bbtn" (click)="restoreBranches()">Undo</button>
            </div>
          }
          @if (shownTickets().length) {
            <div class="sh">Tickets</div>
            @for (tb of shownTickets(); track tb.b.name) {
              <div class="brw">
                <button type="button" class="br" [class.on]="selectedBranch() === tb.b.name" [class.picked]="picked().has(tb.b.name)" [title]="tb.b.name + ' · ' + tb.t.title" (click)="onBranchClick(tb.b, $event)" (contextmenu)="onBranchContext(tb.b, $event)">
                  <span class="bdot" [style.background]="branchColor(tb.b)"></span>
                  <span class="bn mono">T-{{ tb.t.id }}</span>
                  <span class="bs">{{ state(tb.t) }}</span>
                  @if (mergeBadge(tb.b); as mb) { <span class="mbadge" [class.merged]="mb === 'merged'" [title]="mergeTip(tb.b)">{{ mb }}</span> }
                  <span class="bc mono">{{ counts(tb.b) }}</span>
                </button>
                @if (selectable(tb.b)) {
                  <button type="button" class="bdel" [attr.aria-label]="'Delete branch ' + tb.b.name" title="Delete branch" (click)="requestDelete([tb.b.name], true)">
                    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" aria-hidden="true"><path d="M2 3h8M4.5 3V2h3v1M3 3l.5 7h5L9 3"/></svg>
                  </button>
                }
              </div>
            }
          }
          @if (shownRemote().length) {
            <div class="sh">Remote</div>
            @for (b of shownRemote(); track b.name) {
              <div class="brw">
                <button type="button" class="br" [class.on]="selectedBranch() === b.name" [title]="b.name" (click)="pickBranch(b)">
                  <span class="bdot ring"></span>
                  <span class="bn mono">{{ b.name }}</span>
                </button>
                @if (remoteDeletable(b)) {
                  <button type="button" class="bdel" [attr.aria-label]="'Delete remote branch ' + b.name" title="Delete from remote" (click)="requestDeleteRemote(b)">
                    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" aria-hidden="true"><path d="M2 3h8M4.5 3V2h3v1M3 3l.5 7h5L9 3"/></svg>
                  </button>
                }
              </div>
            }
          }
          @if (shownTags().length) {
            <div class="sh">Tags</div>
            @for (t of visibleTags(); track t.name) {
              <button type="button" class="br" [title]="t.name" (click)="pick(t.hash)">
                <span class="bn mono muted">{{ t.name }}</span>
                <span class="bc mono">{{ when(t.timeSecs) }}</span>
              </button>
            }
            @if (shownTags().length > TAGS_COLLAPSED) {
              <button type="button" class="bbtn bmerged" [attr.aria-expanded]="tagsOpen()" (click)="tagsOpen.set(!tagsOpen())">
                {{ tagsOpen() || filtering() ? 'Show fewer' : 'Show all ' + shownTags().length }}
              </button>
            }
          }
          @if (shownStashes().length) {
            <div class="sh">Stashes</div>
            @for (st of shownStashes(); track st.hash) {
              <button type="button" class="br stash" [class.on]="selectedStash() === st.hash" [title]="st.name + ' · ' + st.message" (click)="pickStash(st)">
                <span class="bn mono">{{ st.message }}</span>
                <span class="bc mono">{{ st.branch ? st.branch + ' · ' : '' }}{{ when(st.timeSecs) }}</span>
              </button>
            }
          }
        }
      </nav>
      @if (mergePlan(); as m) {
        <hmx-confirm-dialog [title]="'Merge ' + m.source + ' into ' + m.target + '?'" [body]="mergeBody(m)" [items]="[{ label: m.source + ' → ' + m.target, note: m.commits + (m.commits === 1 ? ' commit' : ' commits') }]" confirmLabel="Merge" (confirmed)="confirmMerge()" (cancelled)="mergePlan.set(null)" />
      }
      @if (dropPlan(); as st) {
        <hmx-confirm-dialog title="Drop this stash?" body="The stashed changes are deleted and cannot be brought back from here." [items]="[{ label: st.message, note: st.name + (st.branch ? ' on ' + st.branch : '') }]" confirmLabel="Drop stash" [danger]="true" (confirmed)="confirmDrop()" (cancelled)="dropPlan.set(null)" />
      }
      @if (confirming(); as c) {
        <hmx-confirm-dialog [title]="confirmTitle()" [body]="confirmBody()" [items]="c" [confirmLabel]="pendingRemote ? 'Delete from remote' : 'Delete'" [danger]="true" (confirmed)="confirmDelete()" (cancelled)="confirming.set(null)" />
      }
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
        @if (stashEntry(); as st) {
          <div class="dh">
            <div class="refs"><span class="ref tag mono">{{ st.name }}</span></div>
            <h2 class="dt">{{ st.message }}</h2>
            <dl class="kv">
              <dt>Branch</dt>
              <dd>{{ st.branch || 'unknown' }}</dd>
              <dt>Stashed</dt>
              <dd>{{ when(st.timeSecs) }} ago</dd>
              @if (files(); as fs) {
                <dt>Changes</dt>
                <dd class="mono">{{ fs.length }} {{ fs.length === 1 ? 'file' : 'files' }}</dd>
              }
            </dl>
            <div class="sacts" role="group" aria-label="Stash actions">
              <button type="button" class="bbtn" [disabled]="busyStash()" (click)="applyStash(st, false)">Apply</button>
              <button type="button" class="bbtn" [disabled]="busyStash()" (click)="applyStash(st, true)">Pop</button>
              <button type="button" class="bbtn danger" [disabled]="busyStash()" (click)="dropPlan.set(st)">Drop…</button>
            </div>
          </div>
          <div class="files"><ng-container *ngTemplateOutlet="filesTpl" /></div>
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
          <div class="files"><ng-container *ngTemplateOutlet="filesTpl" /></div>
        } @else if (loaded() && graph()) {
          <div class="empty">Pick a commit to see its changes.</div>
        }
      </aside>
      <ng-template #filesTpl>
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
      </ng-template>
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
    .brw { position: relative; display: flex; align-items: center; }
    .brw .br { flex: 1; min-width: 0; }
    .br.picked { background: var(--selected); color: var(--text); box-shadow: inset 0 0 0 1px var(--accent); }
    .bmenu { position: fixed; z-index: 50; min-width: 150px; padding: 4px; border: 1px solid var(--hairline); border-radius: 8px; background: var(--surface); box-shadow: 0 6px 20px color-mix(in srgb, var(--shade) 35%, transparent); }
    .bmenu button { display: block; width: 100%; min-height: 26px; padding: 0 10px; border: 0; border-radius: 5px; background: transparent; color: var(--text); text-align: left; font-size: calc(12px * var(--text-scale, 1)); }
    .bmenu button:hover:not(:disabled) { background: var(--hover); }
    .bmenu button.danger { color: var(--danger); }
    .bdel { position: absolute; right: 4px; top: 50%; transform: translateY(-50%); display: none; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 5px; background: var(--hover); color: var(--text-3); }
    .brw:hover .bdel, .bdel:focus-visible { display: grid; }
    .brw:hover .bc { visibility: hidden; }
    .bren { position: absolute; right: 28px; top: 50%; transform: translateY(-50%); display: none; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 5px; background: var(--hover); color: var(--text-3); }
    .brw:hover .bren, .bren:focus-visible { display: grid; }
    .bren:hover { color: var(--text); background: var(--selected); }
    .bren-in { flex: 1; min-width: 0; height: 26px; margin: 0 2px; padding: 0 8px; border: 1px solid var(--accent); border-radius: 6px; background: transparent; color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .bdel:hover { color: var(--danger); background: var(--selected); }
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
    .bfilter { position: relative; display: flex; align-items: center; margin: 0 2px 4px; }
    .bfin { flex: 1; min-width: 0; height: 26px; padding: 0 8px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text); font: inherit; font-size: calc(12px * var(--text-scale, 1)); }
    .bfin:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .bfc { position: absolute; right: 24px; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); pointer-events: none; }
    .bmerge { display: flex; flex-direction: column; gap: 6px; margin: 2px 2px 8px; padding: 8px 10px; border: 1px solid color-mix(in srgb, var(--danger) 50%, transparent); border-radius: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .bmerge ul { margin: 0; padding: 0 0 0 14px; overflow-wrap: anywhere; font-size: calc(11.5px * var(--text-scale, 1)); }
    .bmerge .bbtn { align-self: flex-start; }
    .bmergego { margin: 0 2px 6px; align-self: stretch; text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sacts { display: flex; gap: 6px; }
    .stash .bc { max-width: 50%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .bnone { padding: 8px 10px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .mbadge { flex: none; font-size: calc(10px * var(--text-scale, 1)); color: var(--text-3); border: 1px solid var(--hairline); border-radius: 4px; padding: 0 4px; }
    .mbadge.merged { color: var(--accent); border-color: color-mix(in srgb, var(--accent) 40%, transparent); }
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

  protected readonly TAGS_COLLAPSED = TAGS_COLLAPSED;
  /** Sidebar filter text. */
  protected readonly filter = signal('');
  protected readonly tagsOpen = signal(false);
  private readonly needle = computed(() => this.filter().trim().toLowerCase());
  protected readonly filtering = computed(() => !!this.needle());
  protected readonly shownLocal = computed(() => this.localBranches().filter((b) => this.hit(b.name)));
  protected readonly shownTickets = computed(() => this.ticketBranches().filter(({ b, t }) => this.hit(b.name, `t-${t.id}`, t.title)));
  protected readonly shownRemote = computed(() => this.remoteBranches().filter((b) => this.hit(b.name)));
  protected readonly shownTags = computed(() => (this.graph()?.tags ?? []).filter((t) => this.hit(t.name)));
  protected readonly visibleTags = computed(() => {
    const t = this.shownTags();
    return this.tagsOpen() || this.filtering() ? t : t.slice(0, TAGS_COLLAPSED);
  });
  protected readonly filterCount = computed(() => this.shownLocal().length + this.shownTickets().length + this.shownRemote().length + this.shownTags().length + this.shownStashes().length);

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
      const hash = this.stashEntry()?.hash ?? this.selectedCommit()?.hash ?? null;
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
      this.api.gitStashList(ws).catch(() => [] as StashDto[]),
    ])
      .then(([g, s, t, m, st]) => {
        if (!this.alive || seq !== this.seq) return;
        this.graph.set(g);
        this.status.set(s);
        this.tickets.set(t);
        this.mergeConflicts.set(m);
        this.stashes.set(st);
        if (this.selectedStash() && !st.some((x) => x.hash === this.selectedStash())) this.selectedStash.set(null);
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
    this.selectedStash.set(null);
    this.selected.set(hash);
    this.scrollTo(hash);
  }

  protected pickBranch(b: BranchDto): void {
    this.selected.set(b.hash);
    this.selectedStash.set(null);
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

  /** Open right-click menu: viewport position and how many branches it acts on. */
  protected readonly menu = signal<{ x: number; y: number; count: number } | null>(null);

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
    if (!this.selectable(b)) return;
    e.preventDefault();
    if (!this.picked().has(b.name)) {
      this.picked.set(new Set([b.name]));
      this.anchor = b.name;
    }
    this.menu.set({ x: e.clientX, y: e.clientY, count: this.picked().size });
  }

  protected deletePicked(): void {
    const names = [...this.picked()];
    this.menu.set(null);
    this.requestDelete(names, names.some((n) => this.ticketByBranch().has(n)));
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

  protected deletedLabel(): string {
    const d = this.deleted();
    return d.length === 1 ? d[0].name : `${d.length} branches`;
  }

  private async runDeleteRemote(name: string): Promise<void> {
    this.busyDelete.set(true);
    this.error.set('');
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
      if (err) this.error.set(err);
      this.busyDelete.set(false);
    }
  }

  private async runDelete(names: string[]): Promise<void> {
    const ws = this.workspaceId();
    this.busyDelete.set(true);
    this.error.set('');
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
      // After the reload, which clears the error line on success.
      if (this.alive && failed.length) this.error.set(failed.map((r) => `${r.name}: ${r.error}`).join('\n'));
    } catch (e) {
      if (this.alive) this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      if (this.alive) this.busyDelete.set(false);
    }
  }

  protected async restoreBranches(): Promise<void> {
    const list = this.deleted();
    if (!list.length) return;
    this.error.set('');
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
    if (this.alive && errors.length) this.error.set(errors.join('\n'));
  }

  protected readonly stashes = signal<StashDto[]>([]);
  protected readonly selectedStash = signal<string | null>(null);
  protected readonly stashEntry = computed(() => this.stashes().find((s) => s.hash === this.selectedStash()) ?? null);
  protected readonly shownStashes = computed(() => this.stashes().filter((s) => this.hit(s.message, s.branch, s.name)));
  protected readonly dropPlan = signal<StashDto | null>(null);
  protected readonly busyStash = signal(false);
  protected readonly stashConflicts = signal<{ op: string; files: string[] } | null>(null);

  protected pickStash(st: StashDto): void {
    this.selectedBranch.set(null);
    this.selectedStash.set(st.hash);
  }

  protected async applyStash(st: StashDto, pop: boolean): Promise<void> {
    this.busyStash.set(true);
    this.error.set('');
    this.stashConflicts.set(null);
    let err = '';
    let conflicts: string[] = [];
    try {
      conflicts = (await this.api.gitStashApply(this.workspaceId(), st.hash, pop)).conflicts;
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    this.cache.clear();
    this.changed.emit();
    await this.reload();
    if (!this.alive) return;
    if (conflicts.length) this.stashConflicts.set({ op: pop ? 'pop' : 'apply', files: conflicts });
    if (err) this.error.set(err);
    this.busyStash.set(false);
  }

  protected async confirmDrop(): Promise<void> {
    const st = this.dropPlan();
    this.dropPlan.set(null);
    if (!st) return;
    this.busyStash.set(true);
    this.error.set('');
    let err = '';
    try {
      await this.api.gitStashDrop(this.workspaceId(), st.hash);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    if (!this.alive) return;
    await this.reload();
    if (!this.alive) return;
    if (err) this.error.set(err);
    this.busyStash.set(false);
  }

  /** Conflicted files of a merge in progress, else null. */
  protected readonly mergeConflicts = signal<string[] | null>(null);
  protected readonly mergePlan = signal<MergePreviewDto | null>(null);
  protected readonly busyMerge = signal(false);

  /** The picked branch, when it could be merged into the checked-out one. */
  protected readonly mergeSource = computed(() => {
    const name = this.selectedBranch();
    const b = this.graph()?.branches.find((x) => x.name === name);
    return b && !b.current && this.status()?.branch && !this.status()?.detached ? b.name : null;
  });

  protected mergeBody(m: MergePreviewDto): string {
    if (!m.commits) return `${m.target} already has everything on ${m.source}.`;
    return m.fastForward ? `${m.target} moves forward to ${m.source}; no merge commit.` : `Creates a merge commit on ${m.target}.`;
  }

  protected async requestMerge(source: string): Promise<void> {
    this.error.set('');
    try {
      const plan = await this.api.gitMergePreview(this.workspaceId(), source);
      if (this.alive) this.mergePlan.set(plan);
    } catch (e) {
      if (this.alive) this.error.set(e instanceof Error ? e.message : String(e));
    }
  }

  protected async confirmMerge(): Promise<void> {
    const m = this.mergePlan();
    this.mergePlan.set(null);
    if (!m) return;
    this.busyMerge.set(true);
    this.error.set('');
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
      if (err) this.error.set(err);
      this.busyMerge.set(false);
    }
  }

  protected async abortMerge(): Promise<void> {
    this.busyMerge.set(true);
    this.error.set('');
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
      if (err) this.error.set(err);
      this.busyMerge.set(false);
    }
  }

  /** The branch being renamed inline. */
  protected readonly renaming = signal<string | null>(null);

  protected startRename(b: BranchDto): void {
    this.error.set('');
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
    this.error.set('');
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
    if (this.alive && err) this.error.set(`Rename failed: ${err}`);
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

  private scrollTo(hash: string): void {
    queueMicrotask(() => {
      const el = this.host.nativeElement.querySelector<HTMLElement>(`.crow[data-hash="${hash}"]`);
      el?.scrollIntoView?.({ block: 'nearest' });
    });
  }
}
