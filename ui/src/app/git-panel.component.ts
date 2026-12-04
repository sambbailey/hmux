import {
  AfterViewInit,
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import { HmuxApi, type BranchDto, type GitFileDiffDto, type GitFileDto, type GitLogDto, type GitStatusDto, type LastCommitDto, type TicketDto } from './api.service';
import { GitViewService } from './git/git-view.service';
import { DiffRow, lineDiff } from './diff';
import { commitLabel, defaultSelection, groupFiles, pushConfirmText, pushLabel, totals } from './git-panel';
import { ago } from './notifications.service';

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
const POLL_MS = 30_000;
const LOG_LIMIT = 200;
/** Subjects listed under the push confirmation. */
const CONFIRM_SUBJECTS = 5;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Tab = 'changes' | 'history';
type Group = 'tracked' | 'untracked';

const STATUS_MARK: Record<GitFileDto['status'], string> = {
  modified: 'M',
  added: 'A',
  deleted: 'D',
  renamed: 'R',
  untracked: 'U',
  conflicted: '!',
};

/**
 * Git overlay for the workspace's main checkout (same pattern as Settings):
 * Changes (Tracked and Untracked files with +N −N, a diff pane, checkboxes and
 * a commit box) and History (unpushed commits), with Push behind a confirm.
 * Escape cancels a pending confirm first, then closes. Only commit and push
 * write; nothing is forced.
 */
@Component({
  selector: 'hmx-git-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '[class.embedded]': 'embedded()',
    '(click)': 'onBackdrop($event)',
    '(keydown)': 'onKeydown($event)',
    '(window:focus)': 'reload()',
    '(document:pointerdown)': 'onDocPointer($event)',
  },
  template: `
    <div #dialog class="dialog" [attr.role]="embedded() ? null : 'dialog'" [attr.aria-modal]="embedded() ? null : 'true'" [attr.aria-labelledby]="embedded() ? null : 'git-title'" tabindex="-1">
      <header class="head">
        @if (!embedded()) {
          <h2 id="git-title" class="title">Git</h2>
        }
        @if (status(); as s) {
          <div class="bwrap">
            <button type="button" class="bsw mono" title="Switch branch" aria-haspopup="dialog" [attr.aria-expanded]="branchMenu()" [disabled]="!!busy()" (click)="toggleBranchMenu()">
              <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><circle cx="3" cy="2.5" r="1.3"/><circle cx="3" cy="9.5" r="1.3"/><circle cx="9" cy="4.5" r="1.3"/><path d="M3 3.8v4.4M9 5.8c0 2-6 1-6 2.4"/></svg>
              <span class="bname">{{ s.branch }}</span>
              <svg class="chev" width="9" height="9" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 3l2.5 2.5L6.5 3" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
            </button>
            @if (branchMenu()) {
              <div class="hmx-pop bmenu" role="dialog" aria-label="Switch branch">
                <input #bq class="bsearch" placeholder="Switch to or create branch…" aria-label="Branch name" spellcheck="false" [value]="branchQuery()" (input)="branchQuery.set($any($event.target).value)" (keydown.enter)="enterBranch()" />
                @for (b of branchOptions(); track b.name) {
                  <button type="button" class="mi" [class.cur]="b.name === s.branch" [disabled]="b.name === s.branch" (click)="switchTo(b.name)">
                    <span class="mono mn">{{ b.name }}</span>
                    <span class="h">{{ b.name === s.branch ? 'current' : b.name === defaultBranch() ? 'default' : '' }}</span>
                  </button>
                }
                @if (ticketOptions().length) {
                  <div class="sep"></div>
                  @for (t of ticketOptions(); track t.id) {
                    <button type="button" class="mi" [title]="t.branch ?? ''" (click)="openTicketFromMenu(t.id)">
                      <span class="mono">T-{{ t.id }}</span><span class="mt">{{ t.title }}</span><span class="h">ticket ›</span>
                    </button>
                  }
                }
                @if (canCreate()) {
                  <div class="sep"></div>
                  <button type="button" class="mi" (click)="createBranch()">+ Create <span class="mono">{{ branchQuery().trim() }}</span> from here</button>
                }
                @if (!branchOptions().length && !ticketOptions().length && !canCreate()) {
                  <div class="mi muted">No other branches.</div>
                }
              </div>
            }
          </div>
          @if (s.ahead || s.behind) {
            <span class="counts mono">
              @if (s.ahead) { <span>↑{{ s.ahead }}</span> }
              @if (s.behind) { <span>↓{{ s.behind }}</span> }
            </span>
          }
          <span class="upstream">{{ s.upstream ? s.upstream : s.base ? 'no upstream · compared with ' + s.base : 'no upstream' }}</span>
        }
        <span class="spacer"></span>
        @if (status(); as s) {
          @if (fetchedText(); as ft) {
            <span class="fetched">{{ ft }}</span>
          }
          <button type="button" class="btn" [disabled]="svc.fetching() || !!busy()" (click)="doFetch()">{{ svc.fetching() ? 'Fetching…' : 'Fetch' }}</button>
          @if (s.upstream && s.behind) {
            <button type="button" class="btn" [disabled]="!!busy()" (click)="doPull()">{{ busy() === 'pull' ? 'Pulling…' : 'Pull ↓' + s.behind }}</button>
          }
          <button type="button" class="btn" [disabled]="!push().enabled || !!busy()" (click)="askPush()">
            {{ busy() === 'push' ? 'Pushing…' : push().text }}
          </button>
        }
        @if (!embedded()) {
          <button type="button" class="close" aria-label="Close" (click)="close.emit()">
            <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18" /></svg>
          </button>
        }
      </header>

      @if (confirming() && status(); as s) {
        <div class="confirm" role="alertdialog" aria-labelledby="git-confirm-text">
          <div id="git-confirm-text" class="confirm-text">{{ confirmText() }}</div>
          @if (log().commits.length) {
            <ul class="confirm-list">
              @for (c of confirmCommits(); track c.hash) {
                <li><span class="mono hash">{{ c.short }}</span> {{ c.subject }}</li>
              }
              @if (log().total > confirmCommits().length) {
                <li class="muted">and {{ log().total - confirmCommits().length }} more</li>
              }
            </ul>
          }
          <div class="confirm-actions">
            <button type="button" class="btn" (click)="confirming.set(false)">Cancel</button>
            <button type="button" class="btn primary" (click)="doPush()">{{ s.upstream ? 'Push' : 'Publish' }}</button>
          </div>
        </div>
      }
      @if (notice(); as n) {
        <div class="notice" role="status">{{ n }}</div>
      }
      @if (error(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }

      @if (!loaded()) {
        <div class="empty">Loading…</div>
      } @else if (!status()) {
        <div class="empty">This folder is not a git repository.</div>
      } @else {
        @if (!embedded()) {
        <div class="tabs" role="tablist" aria-label="Git views">
          <button type="button" role="tab" class="tab" [class.on]="tab() === 'changes'" [attr.aria-selected]="tab() === 'changes'" (click)="tab.set('changes')">
            Changes ({{ files().length }})
          </button>
          <button type="button" role="tab" class="tab" [class.on]="tab() === 'history'" [attr.aria-selected]="tab() === 'history'" (click)="tab.set('history')">
            History
          </button>
        </div>
        }

        @if (tab() === 'changes') {
          <div class="body" role="tabpanel" aria-label="Changes">
            <div class="side">
              <div class="files">
                @if (!files().length) {
                  <div class="empty">No uncommitted changes.</div>
                }
                @for (g of groups(); track g.id) {
                  @if (g.files.length) {
                    <div class="group">
                      <label class="group-head">
                        <input
                          type="checkbox"
                          class="group-box"
                          [attr.data-group]="g.id"
                          [checked]="groupState(g.files) === 'all'"
                          [indeterminate]="groupState(g.files) === 'some'"
                          [attr.aria-label]="'Select all ' + g.label.toLowerCase() + ' files'"
                          (change)="toggleGroup(g.files, $any($event.target).checked)"
                        />
                        <span class="group-name">{{ g.label }}</span>
                        <span class="muted">{{ g.files.length }}</span>
                        @if (g.id === 'tracked') {
                          <span class="sum mono">
                            <span class="add">+{{ sum().added }}</span> <span class="del">−{{ sum().removed }}</span>
                          </span>
                        }
                      </label>
                      @for (f of g.files; track f.path) {
                        <div class="file" [class.sel]="diffPath() === f.path">
                          <input
                            type="checkbox"
                            class="file-box"
                            [checked]="selection().has(f.path)"
                            [attr.aria-label]="'Include ' + f.path"
                            (change)="toggleFile(f.path, $any($event.target).checked)"
                          />
                          <button type="button" class="file-btn" [attr.aria-pressed]="diffPath() === f.path" [title]="f.path" (click)="showDiff(f)">
                            <span class="mark" [attr.data-status]="f.status" aria-hidden="true">{{ mark(f) }}</span>
                            <span class="fname">{{ f.name }}</span>
                            <span class="fdir muted"><bdi>{{ f.dir }}</bdi></span>
                            @if (f.added !== null && f.removed !== null) {
                              <span class="counts-col mono"><span class="add">+{{ f.added }}</span> <span class="del">−{{ f.removed }}</span></span>
                            }
                          </button>
                        </div>
                      }
                    </div>
                  }
                }
              </div>
              <form class="commit" (submit)="$event.preventDefault(); doCommit()">
                <div class="msgwrap" [class.writing]="writing()">
                  @if (writing()) {
                    <div class="shim" role="status" aria-label="Claude is writing a commit message"><i></i><i></i></div>
                  }
                  <textarea
                    class="msg"
                    rows="3"
                    [attr.placeholder]="amending() ? 'Message for the amended commit' : 'Commit message'"
                    aria-label="Commit message"
                    spellcheck="false"
                    [hidden]="writing()"
                    [value]="message()"
                    (input)="message.set($any($event.target).value)"
                    (keydown.meta.enter)="$event.preventDefault(); doCommit($any($event).shiftKey)"
                    (keydown.control.enter)="$event.preventDefault(); doCommit($any($event).shiftKey)"
                  ></textarea>
                  <div class="msgbar">
                    <button type="button" class="ai" [disabled]="!writing() && !selection().size" [title]="selection().size ? 'Claude reads the diff of the checked files' : 'Check some files first'" (click)="writing() ? stopWriting() : writeMessage()">
                      <svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1l1.2 3.3L10.5 5.5 7.2 6.7 6 10 4.8 6.7 1.5 5.5l3.3-1.2z" fill="currentColor"/></svg>
                      {{ writing() ? 'Writing… Esc to stop' : message().trim() ? 'Rewrite with Claude' : 'Write with Claude' }}
                    </button>
                    <span class="kbd mono">⌘↩</span>
                  </div>
                </div>
                <div class="split">
                  <button type="submit" class="btn primary main" [disabled]="!canCommit()">
                    {{ busy() === 'commit' ? (amending() ? 'Amending…' : 'Committing…') : amending() ? amendText() : commitText() }}
                  </button>
                  <button type="button" class="btn primary more" aria-label="More ways to commit" aria-haspopup="menu" [attr.aria-expanded]="commitMenu()" [disabled]="!canOpenMenu()" (click)="commitMenu.set(!commitMenu())">
                    <svg width="9" height="9" viewBox="0 0 8 8" aria-hidden="true"><path d="M1.5 3l2.5 2.5L6.5 3" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>
                  </button>
                  @if (commitMenu()) {
                    <div class="hmx-pop cmenu" role="menu">
                      <button type="button" role="menuitem" class="mi" [disabled]="!amending() && !canCommitPlain()" (click)="amending() ? pickMode('commit') : doCommit()">Commit<span class="h mono">⌘↩</span></button>
                      <button type="button" role="menuitem" class="mi" [disabled]="!canCommitPlain()" (click)="commitMenu.set(false); doCommit(true)">Commit and push<span class="h mono">⇧⌘↩</span></button>
                      <div class="sep"></div>
                      <button type="button" role="menuitem" class="mi" [disabled]="!canAmendLast()" [title]="amendTitle()" (click)="pickMode('amend')">Amend last commit<span class="h mono">{{ last()?.short }}</span></button>
                    </div>
                  }
                </div>
                @if (amending()) {
                  <button type="button" class="linkbtn" (click)="pickMode('commit')">Cancel amend</button>
                }
                @if (undone(); as u) {
                  <div class="last toast" role="status">
                    <span class="ls">Undid <span class="mono">{{ u.short }}</span>. {{ u.count }} {{ u.count === 1 ? 'file' : 'files' }} back in Changes.</span>
                    <button type="button" class="linkbtn" [disabled]="!!busy()" (click)="redo()">Redo</button>
                  </div>
                } @else if (last(); as l) {
                  <div class="last">
                    <span class="muted">Last</span>
                    <span class="ls" [title]="l.message">{{ l.subject }}</span>
                    <span class="mono muted lm">{{ l.short }} · {{ l.pushed ? 'pushed' : when(l.timeSecs) }}</span>
                    @if (l.undoable) {
                      <button type="button" class="linkbtn undo" [disabled]="!!busy()" title="Take this commit back; its changes stay in your files" (click)="undo()">
                        <svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4 2.5L1.5 5 4 7.5M1.5 5h6a3 3 0 010 6H6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>
                        Undo
                      </button>
                    }
                  </div>
                }
              </form>
            </div>
            <div class="diff-pane" aria-live="polite">
              @if (diffPath(); as p) {
                <div class="diff-head mono">{{ p }}</div>
                @if (diffError(); as e) {
                  <div class="note">{{ e }}</div>
                } @else if (diff(); as d) {
                  @if (d.binary) {
                    <div class="note">Binary file.</div>
                  } @else if (d.tooLarge) {
                    <div class="note">Too large to show.</div>
                  } @else if (!rows().length) {
                    <div class="note">No textual changes.</div>
                  } @else {
                    <div class="diff mono">
                      @for (r of rows(); track $index) {
                        <div class="row" [class.add]="r.kind === 'add'" [class.del]="r.kind === 'del'" [class.gap]="r.kind === 'gap'">
                          @if (r.kind === 'gap') {
                            <span class="txt">⋯</span>
                          } @else {
                            <span class="no">{{ r.no }}</span>
                            <span class="sign">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span>
                            <span class="txt">{{ r.text }}</span>
                          }
                        </div>
                      }
                    </div>
                  }
                } @else {
                  <div class="note">Loading…</div>
                }
              } @else {
                <div class="note">Select a file to see its diff.</div>
              }
            </div>
          </div>
        } @else {
          <div class="history" role="tabpanel" aria-label="History">
            @if (!log().commits.length) {
              <div class="empty">{{ upToDate() }}</div>
            } @else {
              <ul class="commits">
                @for (c of log().commits; track c.hash) {
                  <li class="commit-row">
                    <span class="mono hash">{{ c.short }}</span>
                    <span class="subject">{{ c.subject }}</span>
                    <span class="muted who">{{ c.author }} · {{ when(c.timeSecs) }}</span>
                  </li>
                }
              </ul>
              @if (log().total > log().commits.length) {
                <div class="muted more">and {{ log().total - log().commits.length }} more</div>
              }
            }
          </div>
        }
      }
    </div>
  `,
  styles: `
    :host {
      position: fixed; inset: 0; z-index: 100; display: grid; place-items: center;
      padding: 32px; box-sizing: border-box; background: color-mix(in srgb, var(--shade) 55%, transparent);
      animation: fade-in 140ms var(--ease);
    }
    button, input, textarea { font: inherit; color: inherit; }
    button { cursor: default; }
    .dialog {
      display: flex; flex-direction: column; width: min(1000px, 100%); height: min(720px, 100%); overflow: hidden;
      background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px;
      box-shadow: 0 24px 64px color-mix(in srgb, var(--shade) 50%, transparent);
      outline: none; animation: pop-in 160ms var(--ease);
    }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    @keyframes pop-in { from { opacity: 0; transform: scale(0.98); } to { opacity: 1; transform: none; } }
    @media (prefers-reduced-motion: reduce) { :host, .dialog { animation: none; } }
    /* Inside the Git view's Changes tab: no backdrop, no frame. */
    :host(.embedded) { position: static; inset: auto; z-index: auto; display: flex; flex: 1; min-height: 0; padding: 0; background: none; animation: none; }
    :host(.embedded) .dialog { width: 100%; height: 100%; border: 0; border-radius: 0; box-shadow: none; background: transparent; animation: none; }
    .head { flex: none; display: flex; align-items: center; gap: 10px; min-height: 48px; padding: 0 12px 0 20px; border-bottom: 1px solid var(--hairline); }
    .title { margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .branch { color: var(--text); }
    .counts { display: flex; gap: 6px; color: var(--text-2); }
    .upstream { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .spacer { flex: 1; }
    .close { display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .close:hover { background: var(--hover); color: var(--text); }
    .btn {
      min-height: 26px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent;
      color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap;
    }
    .btn:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .btn:disabled { opacity: 0.4; }
    .btn.primary { background: var(--primary-bg); border-color: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .btn.primary:hover:not(:disabled) { background: var(--primary-bg); color: var(--primary-fg); }
    :is(button, input, textarea):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--mono, ui-monospace, monospace); }
    .muted { color: var(--text-3); }
    .confirm { flex: none; padding: 12px 20px; border-bottom: 1px solid var(--hairline); background: var(--surface); display: flex; flex-direction: column; gap: 8px; }
    .confirm-text { color: var(--text); font-weight: 500; }
    .confirm-list { margin: 0; padding: 0; list-style: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .confirm-actions { display: flex; gap: 8px; justify-content: flex-end; }
    .notice { flex: none; padding: 8px 20px; color: var(--st-done); border-bottom: 1px solid var(--hairline); }
    .error { flex: none; padding: 8px 20px; color: var(--danger); border-bottom: 1px solid var(--danger-line); white-space: pre-wrap; overflow-wrap: anywhere; max-height: 30%; overflow: auto; }
    .empty { padding: 24px 20px; color: var(--text-3); }
    .tabs { flex: none; display: flex; gap: 2px; padding: 8px 14px 0; border-bottom: 1px solid var(--hairline); }
    .tab { padding: 6px 12px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--text-3); }
    .tab:hover { color: var(--text); }
    .tab.on { color: var(--text); border-bottom-color: var(--text-2); }
    .body { flex: 1; min-height: 0; display: flex; }
    .side { flex: none; width: 380px; display: flex; flex-direction: column; border-right: 1px solid var(--hairline); min-height: 0; }
    .files { flex: 1; min-height: 0; overflow: auto; padding: 6px 0; }
    .group-head { display: flex; align-items: center; gap: 8px; padding: 6px 14px; color: var(--text-2); font-size: calc(11.5px * var(--text-scale, 1)); text-transform: uppercase; letter-spacing: 0.04em; }
    .group-name { font-weight: 600; }
    .sum { margin-left: auto; text-transform: none; letter-spacing: 0; }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .file { display: flex; align-items: center; gap: 6px; padding: 0 10px 0 14px; }
    .file:hover { background: var(--hover); }
    .file.sel { background: var(--selected); }
    .file-btn { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 4px; border: 0; background: transparent; text-align: left; color: var(--text); }
    .mark { flex: none; width: 1.2em; text-align: center; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .mark[data-status='conflicted'] { color: var(--danger); }
    .fname { flex: none; max-width: 55%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .fdir { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: calc(11.5px * var(--text-scale, 1)); direction: rtl; text-align: left; }
    .counts-col { flex: none; font-size: calc(11.5px * var(--text-scale, 1)); }
    .commit { flex: none; display: flex; flex-direction: column; gap: 8px; padding: 10px 14px 14px; border-top: 1px solid var(--hairline); }
    .msg { resize: none; box-sizing: border-box; width: 100%; padding: 8px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--input-bg); color: var(--text); }
    .msg:focus-visible { border-color: var(--focus-border); }
    .msgwrap { position: relative; display: flex; flex-direction: column; border: 1px solid var(--field-border); border-radius: 8px; background: var(--input-bg); }
    .msgwrap:focus-within { border-color: var(--focus-border); }
    .msgwrap .msg { border: 0; background: transparent; padding: 10px 12px 4px; min-height: 64px; }
    .msgwrap .msg:focus-visible { outline: none; }
    .msgbar { display: flex; align-items: center; justify-content: space-between; padding: 4px 6px 6px; }
    .ai { display: inline-flex; align-items: center; gap: 6px; min-height: 24px; padding: 0 8px; border: 0; border-radius: 6px; background: color-mix(in srgb, var(--accent) 14%, transparent); color: var(--accent); font-size: calc(11.5px * var(--text-scale, 1)); }
    .ai:hover:not(:disabled) { background: color-mix(in srgb, var(--accent) 22%, transparent); }
    .ai:disabled { opacity: 0.45; }
    .kbd { color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); }
    .shim { display: flex; flex-direction: column; gap: 10px; padding: 14px 12px 8px; min-height: 52px; box-sizing: border-box; }
    .shim i { display: block; height: 9px; border-radius: 4px; background: linear-gradient(90deg, var(--hover), var(--selected), var(--hover)); background-size: 200% 100%; animation: shim 1.2s linear infinite; }
    .shim i:first-child { width: 80%; } .shim i:last-child { width: 55%; }
    @keyframes shim { from { background-position: 100% 0; } to { background-position: -100% 0; } }
    @media (prefers-reduced-motion: reduce) { .shim i { animation: none; } }
    .split { position: relative; display: flex; }
    .split .main { flex: 1; min-height: 30px; border-radius: 6px 0 0 6px; }
    .split .more { display: grid; place-items: center; width: 30px; padding: 0; border-radius: 0 6px 6px 0; border-left: 1px solid color-mix(in srgb, var(--primary-fg) 25%, transparent); }
    .cmenu { position: absolute; right: 0; bottom: calc(100% + 6px); min-width: 230px; padding: 5px; z-index: 5; display: flex; flex-direction: column; }
    .mi { display: flex; align-items: center; gap: 8px; min-height: 30px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .mi:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .mi:disabled { opacity: 0.45; }
    .mi.cur { color: var(--text); opacity: 1; }
    .mi .h { margin-left: auto; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .mi .mn, .mi .mt { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .mi .mt { flex: 1; color: var(--text-3); }
    .sep { height: 1px; margin: 4px 6px; background: var(--hairline); }
    .linkbtn { align-self: flex-start; display: inline-flex; align-items: center; gap: 4px; padding: 0; border: 0; background: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .linkbtn:hover:not(:disabled) { color: var(--text); }
    .last { display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 0 10px; border-radius: 8px; background: var(--surface); font-size: calc(12px * var(--text-scale, 1)); }
    .last .ls { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
    .last .lm { flex: none; font-size: calc(11px * var(--text-scale, 1)); }
    .last .linkbtn { align-self: center; }
    .bwrap { position: relative; }
    .bsw { display: inline-flex; align-items: center; gap: 7px; min-height: 28px; max-width: 280px; padding: 0 9px; border: 0; border-radius: 6px; background: var(--hover); color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .bsw:hover:not(:disabled) { background: var(--selected); }
    .bsw .bname { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .bsw .chev { flex: none; color: var(--text-3); }
    .bmenu { position: absolute; left: 0; top: calc(100% + 6px); width: 320px; max-height: 360px; overflow: auto; padding: 5px; z-index: 5; display: flex; flex-direction: column; }
    .bsearch { margin: 0 0 4px; padding: 7px 10px; border: 0; border-bottom: 1px solid var(--hairline); background: transparent; color: var(--text); font: inherit; outline: none; }
    .fetched { color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); white-space: nowrap; }
    .diff-pane { flex: 1; min-width: 0; display: flex; flex-direction: column; overflow: auto; }
    .diff-head { flex: none; padding: 8px 14px; color: var(--text-2); border-bottom: 1px solid var(--hairline); overflow-wrap: anywhere; }
    .note { padding: 16px 14px; color: var(--text-3); }
    .diff { font-size: calc(11.5px * var(--text-scale, 1)); padding: 6px 0; }
    .row { display: flex; min-width: max-content; color: var(--text-2); }
    .row.add { color: var(--diff-add-fg); background: color-mix(in srgb, var(--st-done) 12%, transparent); }
    .row.del { color: var(--diff-del-fg); background: color-mix(in srgb, var(--danger) 12%, transparent); }
    .row.gap { color: var(--text-3); padding-left: 4.5em; }
    .no { flex: none; width: 3.5em; padding-right: 8px; text-align: right; color: var(--text-3); }
    .sign { flex: none; width: 1.5em; }
    .txt { white-space: pre; }
    .history { flex: 1; min-height: 0; overflow: auto; padding: 6px 0; }
    .commits { margin: 0; padding: 0; list-style: none; }
    .commit-row { display: flex; align-items: baseline; gap: 12px; padding: 6px 20px; }
    .commit-row:hover { background: var(--hover); }
    .hash { color: var(--text-3); flex: none; }
    .subject { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
    .who { flex: none; font-size: calc(11.5px * var(--text-scale, 1)); }
    .more { padding: 8px 20px; }
  `,
})
export class GitPanelComponent implements AfterViewInit, OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Start with the push confirm showing (from the pill card's Push). */
  readonly autoPush = input(false);
  /** Shown in the Git view's Changes tab: no title, close, tabs or focus trap. */
  readonly embedded = input(false);
  readonly close = output<void>();
  /** A ticket was picked from the branch menu. */
  readonly openTicket = output<number>();
  /** A commit or push succeeded: the pill should refresh. */
  readonly changed = output<void>();

  private readonly api = inject(HmuxApi);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly dialog = viewChild.required<ElementRef<HTMLElement>>('dialog');

  protected readonly loaded = signal(false);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly log = signal<GitLogDto>({ commits: [], total: 0 });
  protected readonly tab = signal<Tab>('changes');
  protected readonly selection = signal<Set<string>>(new Set());
  protected readonly diffPath = signal<string | null>(null);
  protected readonly diff = signal<GitFileDiffDto | null>(null);
  protected readonly diffError = signal('');
  protected readonly message = signal('');
  protected readonly busy = signal<'commit' | 'push' | 'pull' | 'undo' | 'switch' | null>(null);
  protected readonly svc = inject(GitViewService);
  protected readonly last = signal<LastCommitDto | null>(null);
  /** The commit just undone, until Redo or the next commit. */
  protected readonly undone = signal<{ hash: string; short: string; count: number; message: string } | null>(null);
  protected readonly mode = signal<'commit' | 'amend'>('commit');
  protected readonly amending = computed(() => this.mode() === 'amend');
  protected readonly commitMenu = signal(false);
  protected readonly writing = signal(false);
  protected readonly branchMenu = signal(false);
  protected readonly branchQuery = signal('');
  protected readonly branches = signal<BranchDto[]>([]);
  protected readonly defaultBranch = signal<string | null>(null);
  protected readonly tickets = signal<TicketDto[]>([]);
  private readonly now = signal(Date.now());
  protected readonly confirming = signal(false);
  protected readonly error = signal('');
  protected readonly notice = signal('');

  protected readonly files = computed(() => this.status()?.files ?? []);
  protected readonly groups = computed(() => {
    const g = groupFiles(this.files());
    return [
      { id: 'tracked' as Group, label: 'Tracked', files: g.tracked },
      { id: 'untracked' as Group, label: 'Untracked', files: g.untracked },
    ];
  });
  protected readonly sum = computed(() => totals(this.files().filter((f) => f.tracked)));
  protected readonly push = computed(() => {
    const s = this.status();
    return s ? pushLabel(s) : { text: 'Push', enabled: false };
  });
  protected readonly confirmCommits = computed(() => this.log().commits.slice(0, CONFIRM_SUBJECTS));
  protected readonly confirmText = computed(() => {
    const s = this.status();
    return s ? pushConfirmText(s, this.log().commits) : '';
  });
  protected readonly commitText = computed(() => commitLabel(this.selection().size));
  protected readonly canCommitPlain = computed(() => !!this.message().trim() && this.selection().size > 0 && !this.busy() && !this.writing());
  protected readonly canAmendLast = computed(() => {
    const l = this.last();
    return !!l && !l.pushed && !l.merge && !this.busy();
  });
  /** The commit menu opens only when one of its choices can be taken. */
  protected readonly canOpenMenu = computed(() => !this.busy() && (this.amending() || this.canCommitPlain() || this.canAmendLast()));
  protected readonly canCommit = computed(() =>
    this.amending() ? !!this.message().trim() && this.canAmendLast() && !this.writing() : this.canCommitPlain(),
  );
  protected readonly amendText = computed(() => {
    const n = this.selection().size;
    return n ? `Amend with ${n} ${n === 1 ? 'file' : 'files'}` : 'Amend message';
  });
  protected readonly amendTitle = computed(() => {
    const l = this.last();
    return !l ? 'No commit yet' : l.pushed ? 'Already pushed' : l.merge ? 'The last commit is a merge' : 'Fold the checked files and a new message into ' + l.short;
  });
  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));
  protected readonly branchOptions = computed(() => {
    const q = this.branchQuery().trim().toLowerCase();
    const tickets = this.ticketByBranch();
    return this.branches()
      .filter((b) => !b.remote && !tickets.has(b.name) && (!q || b.name.toLowerCase().includes(q)))
      .sort((a, b) => Number(b.current) - Number(a.current) || Number(b.name === this.defaultBranch()) - Number(a.name === this.defaultBranch()) || b.timeSecs - a.timeSecs);
  });
  protected readonly ticketOptions = computed(() => {
    const q = this.branchQuery().trim().toLowerCase();
    const names = new Set(this.branches().map((b) => b.name));
    return this.tickets()
      .filter((t) => t.branch && names.has(t.branch) && (!q || `t-${t.id} ${t.title}`.toLowerCase().includes(q) || t.branch.toLowerCase().includes(q)))
      .sort((a, b) => b.id - a.id);
  });
  protected readonly canCreate = computed(() => {
    const q = this.branchQuery().trim();
    return !!q && !/\s/.test(q) && !this.branches().some((b) => b.name === q);
  });
  protected readonly fetchedText = computed(() => {
    const at = this.svc.fetchedAt()[this.workspaceId()];
    if (!at) return '';
    const s = ago(at, this.now());
    return s === 'now' ? 'fetched just now' : `fetched ${s} ago`;
  });
  protected readonly upToDate = computed(() => {
    const s = this.status();
    return s?.base ? `Up to date with ${s.base}` : 'No upstream to compare with.';
  });
  protected readonly rows = computed<DiffRow[]>(() => {
    const d = this.diff();
    if (!d || d.binary || d.tooLarge) return [];
    if (d.newText === null) {
      if (d.oldText === null) return [];
      const lines = d.oldText.split('\n');
      if (lines.at(-1) === '') lines.pop();
      return lines.map((text, i) => ({ kind: 'del' as const, no: i + 1, text }));
    }
    const rows = lineDiff(d.oldText, d.newText);
    return d.oldText === null && rows.at(-1)?.kind === 'add' && rows.at(-1)!.text === '' ? rows.slice(0, -1) : rows;
  });

  private autoPushed = false;
  private known = new Set<string>();
  private seq = 0;
  private diffSeq = 0;
  private inflight = false;
  private again = false;
  private alive = true;
  private readonly timer = setInterval(() => this.reload(), POLL_MS);

  private writeSeq = 0;

  constructor() {
    queueMicrotask(() => this.reload());
    // A fetch, pull or switch elsewhere: re-read.
    let first = true;
    effect(() => {
      this.svc.tick();
      if (first) {
        first = false;
        return;
      }
      untracked(() => void this.reload());
    });
    queueMicrotask(() => {
      Promise.resolve().then(() => this.api.boardState(this.workspaceId())).then(
        (b) => this.alive && this.tickets.set(b.tickets),
        () => {},
      );
    });
  }

  ngAfterViewInit(): void {
    if (this.embedded()) return;
    this.dialog().nativeElement.focus({ preventScroll: true });
  }

  ngOnDestroy(): void {
    this.alive = false;
    clearInterval(this.timer);
  }

  protected mark(f: GitFileDto): string {
    return STATUS_MARK[f.status];
  }

  protected when(secs: number): string {
    const s = ago(secs * 1000, Date.now());
    return s === 'now' ? 'just now' : s + ' ago';
  }

  protected groupState(files: GitFileDto[]): 'all' | 'some' | 'none' {
    const n = files.filter((f) => this.selection().has(f.path)).length;
    return n === 0 ? 'none' : n === files.length ? 'all' : 'some';
  }

  protected toggleFile(path: string, on: boolean): void {
    this.selection.update((s) => {
      const n = new Set(s);
      if (on) n.add(path);
      else n.delete(path);
      return n;
    });
  }

  protected toggleGroup(files: GitFileDto[], on: boolean): void {
    this.selection.update((s) => {
      const n = new Set(s);
      for (const f of files) {
        if (on) n.add(f.path);
        else n.delete(f.path);
      }
      return n;
    });
  }

  /** Refresh status and the unpushed log; one request at a time. */
  reload(): Promise<void> {
    if (this.inflight) {
      this.again = true;
      return Promise.resolve();
    }
    this.inflight = true;
    const ws = this.workspaceId();
    const seq = ++this.seq;
    return Promise.all([
      this.api.gitStatus(ws),
      this.api.gitLog(ws, LOG_LIMIT).catch(() => null),
      this.api.gitLastCommit ? this.api.gitLastCommit(ws).catch(() => null) : Promise.resolve(null),
    ])
      .then(([s, l, last]) => {
        if (!this.alive || seq !== this.seq) return;
        this.now.set(Date.now());
        this.applyStatus(s);
        this.log.set(s && l ? l : { commits: [], total: 0 });
        this.last.set(s ? last : null);
        if (this.amending() && !this.canAmendLast() && !this.busy()) this.mode.set('commit');
        this.loaded.set(true);
        if (this.autoPush() && !this.autoPushed) {
          this.autoPushed = true;
          this.askPush();
        }
      })
      .catch((e) => {
        if (!this.alive) return;
        this.loaded.set(true);
        this.error.set(errText(e));
      })
      .finally(() => {
        this.inflight = false;
        if (this.again && this.alive) {
          this.again = false;
          void this.reload();
        }
      });
  }

  /** Keep the user's checkboxes for files still listed; new files get the default. */
  private applyStatus(s: GitStatusDto | null): void {
    this.status.set(s);
    const files = s?.files ?? [];
    const paths = new Set(files.map((f) => f.path));
    const fresh = defaultSelection(files.filter((f) => !this.known.has(f.path)));
    this.selection.update((cur) => {
      const n = new Set([...cur].filter((p) => paths.has(p)));
      for (const p of fresh) n.add(p);
      return n;
    });
    this.known = paths;
    const open = this.diffPath();
    if (open && !paths.has(open)) {
      this.diffPath.set(null);
      this.diff.set(null);
    }
  }

  protected showDiff(f: GitFileDto): void {
    const seq = ++this.diffSeq;
    this.diffPath.set(f.path);
    this.diff.set(null);
    this.diffError.set('');
    this.api.gitFileDiff(this.workspaceId(), f.path).then(
      (d) => {
        if (this.alive && seq === this.diffSeq) this.diff.set(d);
      },
      (e) => {
        if (this.alive && seq === this.diffSeq) this.diffError.set(errText(e));
      },
    );
  }

  /** Re-read the list, then commit (or amend with) the still-present checked files; `push` pushes after. */
  protected async doCommit(push = false): Promise<void> {
    if (!this.canCommit() || (push && this.amending())) return;
    this.error.set('');
    this.notice.set('');
    this.commitMenu.set(false);
    this.busy.set('commit');
    const amend = this.amending();
    try {
      await this.reload();
      const present = new Set(this.files().map((f) => f.path));
      const paths = [...this.selection()].filter((p) => present.has(p));
      if (amend) {
        const l = this.last();
        await this.api.gitAmend(this.workspaceId(), paths, this.message());
        this.notice.set(`Amended ${l?.short ?? 'the last commit'}.`);
        this.mode.set('commit');
      } else {
        if (!paths.length) throw new Error('The selected files no longer have changes.');
        await this.api.gitCommit(this.workspaceId(), paths, this.message());
        this.notice.set(`Committed ${paths.length} ${paths.length === 1 ? 'file' : 'files'}.`);
      }
      this.message.set('');
      this.undone.set(null);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
      return;
    } finally {
      if (this.alive) this.busy.set(null);
    }
    if (push && this.alive) await this.doPush();
  }

  protected pickMode(m: 'commit' | 'amend'): void {
    this.commitMenu.set(false);
    if (m === 'amend' && !this.canAmendLast()) return;
    this.mode.set(m);
    const l = this.last();
    if (m === 'amend' && l && !this.message().trim()) this.message.set(l.message);
    if (m === 'commit' && l && this.message() === l.message) this.message.set('');
  }

  /** Claude drafts a message from the checked files' diff (and the branch's ticket). */
  protected async writeMessage(): Promise<void> {
    const present = new Set(this.files().map((f) => f.path));
    const paths = [...this.selection()].filter((p) => present.has(p));
    if (!paths.length || this.writing()) return;
    const t = this.ticketByBranch().get(this.status()?.branch ?? '');
    const context = t ? `This work is for ticket T-${t.id}: ${t.title}` : null;
    const seq = ++this.writeSeq;
    this.error.set('');
    this.writing.set(true);
    try {
      const m = await this.api.gitSuggestMessage(this.workspaceId(), paths, context);
      if (this.alive && seq === this.writeSeq) this.message.set(m);
    } catch (e) {
      if (this.alive && seq === this.writeSeq) this.error.set(errText(e));
    } finally {
      if (this.alive && seq === this.writeSeq) this.writing.set(false);
    }
  }

  protected stopWriting(): void {
    this.writeSeq++;
    this.writing.set(false);
  }

  protected async undo(): Promise<void> {
    const l = this.last();
    if (!l?.undoable || this.busy()) return;
    this.error.set('');
    this.notice.set('');
    this.busy.set('undo');
    try {
      const r = await this.api.gitUndoCommit(this.workspaceId(), l.hash);
      if (!this.message().trim()) this.message.set(r.message);
      this.mode.set('commit');
      await this.reload();
      this.selection.update((cur) => new Set([...cur, ...r.paths.filter((p) => this.known.has(p))]));
      this.undone.set({ hash: l.hash, short: l.short, count: r.paths.length, message: r.message });
      this.changed.emit();
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
  }

  protected async redo(): Promise<void> {
    const u = this.undone();
    if (!u || this.busy()) return;
    this.error.set('');
    this.busy.set('undo');
    try {
      await this.api.gitRedoCommit(this.workspaceId(), u.hash);
      if (this.message() === u.message) this.message.set('');
      this.undone.set(null);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
  }

  protected async doFetch(): Promise<void> {
    this.error.set('');
    try {
      await this.svc.fetch(this.workspaceId());
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    }
  }

  protected async doPull(): Promise<void> {
    if (this.busy()) return;
    this.error.set('');
    this.notice.set('');
    this.busy.set('pull');
    try {
      const n = await this.api.gitPull(this.workspaceId());
      this.notice.set(n ? `Pulled ${n} ${n === 1 ? 'commit' : 'commits'}.` : 'Already up to date.');
      this.changed.emit();
      this.svc.tick.update((x) => x + 1);
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
  }

  protected toggleBranchMenu(): void {
    if (this.branchMenu()) {
      this.closeBranchMenu();
      return;
    }
    this.commitMenu.set(false);
    this.branchQuery.set('');
    this.branchMenu.set(true);
    this.api.gitGraph(this.workspaceId(), 1).then(
      (g) => {
        if (!this.alive) return;
        this.branches.set(g?.branches ?? []);
        this.defaultBranch.set(g?.defaultBranch ?? null);
      },
      () => {},
    );
    queueMicrotask(() => this.el.nativeElement.querySelector<HTMLInputElement>('.bsearch')?.focus());
  }

  protected closeBranchMenu(): void {
    this.branchMenu.set(false);
    this.el.nativeElement.querySelector<HTMLButtonElement>('.bsw')?.focus();
  }

  protected enterBranch(): void {
    const q = this.branchQuery().trim();
    const exact = this.branchOptions().find((b) => b.name === q) ?? (this.branchOptions().length === 1 ? this.branchOptions()[0] : null);
    if (exact && exact.name !== this.status()?.branch) void this.switchTo(exact.name);
    else if (this.canCreate()) void this.createBranch();
  }

  protected openTicketFromMenu(id: number): void {
    this.branchMenu.set(false);
    this.openTicket.emit(id);
  }

  protected createBranch(): Promise<void> {
    return this.switchTo(this.branchQuery().trim(), true);
  }

  protected async switchTo(name: string, create = false): Promise<void> {
    if (this.busy()) return;
    this.branchMenu.set(false);
    this.error.set('');
    this.notice.set('');
    this.busy.set('switch');
    try {
      await this.api.gitSwitchBranch(this.workspaceId(), name, create);
      this.notice.set(create ? `Created and switched to ${name}.` : `Switched to ${name}.`);
      this.undone.set(null);
      this.mode.set('commit');
      this.changed.emit();
      this.svc.tick.update((x) => x + 1);
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
  }

  /** Clicks outside close the branch and commit menus. */
  protected onDocPointer(e: Event): void {
    const t = e.target as Element | null;
    if (this.branchMenu() && !t?.closest?.('.bwrap')) this.branchMenu.set(false);
    if (this.commitMenu() && !t?.closest?.('.split')) this.commitMenu.set(false);
  }

  protected askPush(): void {
    if (!this.push().enabled || this.busy()) return;
    this.error.set('');
    this.notice.set('');
    this.confirming.set(true);
  }

  protected async doPush(): Promise<void> {
    if (this.busy()) return;
    this.confirming.set(false);
    this.error.set('');
    this.busy.set('push');
    try {
      const r = await this.api.gitPush(this.workspaceId());
      this.notice.set(`Pushed ${r.pushed} ${r.pushed === 1 ? 'commit' : 'commits'} to ${r.upstream}.`);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
  }

  protected onBackdrop(e: MouseEvent): void {
    if (!this.embedded() && e.target === this.el.nativeElement) this.close.emit();
  }

  /** Esc cancels a pending confirm, else closes; Tab cycles inside the dialog. */
  protected onKeydown(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (this.branchMenu()) this.closeBranchMenu();
      else if (this.commitMenu()) this.commitMenu.set(false);
      else if (this.writing()) this.stopWriting();
      else if (this.confirming()) this.confirming.set(false);
      else this.close.emit();
      return;
    }
    if (e.key !== 'Tab' || this.embedded()) return;
    const items = Array.from(this.dialog().nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (!items.length) return;
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (e.shiftKey && (active === first || active === this.dialog().nativeElement)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }
}
