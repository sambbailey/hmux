import {
  AfterViewInit,
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { HmuxApi, type GitFileDiffDto, type GitFileDto, type GitLogDto, type GitStatusDto } from './api.service';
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
    '(click)': 'onBackdrop($event)',
    '(keydown)': 'onKeydown($event)',
    '(window:focus)': 'reload()',
  },
  template: `
    <div #dialog class="dialog" role="dialog" aria-modal="true" aria-labelledby="git-title" tabindex="-1">
      <header class="head">
        <h2 id="git-title" class="title">Git</h2>
        @if (status(); as s) {
          <span class="branch mono">{{ s.branch }}</span>
          @if (s.ahead || s.behind) {
            <span class="counts mono">
              @if (s.ahead) { <span>↑{{ s.ahead }}</span> }
              @if (s.behind) { <span>↓{{ s.behind }}</span> }
            </span>
          }
          <span class="upstream">{{ s.upstream ? 'tracking ' + s.upstream : s.base ? 'no upstream · compared with ' + s.base : 'no upstream' }}</span>
        }
        <span class="spacer"></span>
        @if (status(); as s) {
          <button type="button" class="btn" [disabled]="!push().enabled || !!busy()" (click)="askPush()">
            {{ busy() === 'push' ? 'Pushing…' : push().text }}
          </button>
        }
        <button type="button" class="close" aria-label="Close" (click)="close.emit()">
          <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18" /></svg>
        </button>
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
        <div class="tabs" role="tablist" aria-label="Git views">
          <button type="button" role="tab" class="tab" [class.on]="tab() === 'changes'" [attr.aria-selected]="tab() === 'changes'" (click)="tab.set('changes')">
            Changes ({{ files().length }})
          </button>
          <button type="button" role="tab" class="tab" [class.on]="tab() === 'history'" [attr.aria-selected]="tab() === 'history'" (click)="tab.set('history')">
            History
          </button>
        </div>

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
                            <span class="fdir muted">{{ f.dir }}</span>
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
                <textarea
                  class="msg"
                  rows="3"
                  placeholder="Commit message"
                  aria-label="Commit message"
                  spellcheck="false"
                  [value]="message()"
                  (input)="message.set($any($event.target).value)"
                  (keydown.meta.enter)="doCommit()"
                  (keydown.control.enter)="doCommit()"
                ></textarea>
                <button type="submit" class="btn primary" [disabled]="!canCommit()">
                  {{ busy() === 'commit' ? 'Committing…' : commitText() }}
                </button>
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
  readonly close = output<void>();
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
  protected readonly busy = signal<'commit' | 'push' | null>(null);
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
  protected readonly canCommit = computed(() => !!this.message().trim() && this.selection().size > 0 && !this.busy());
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

  constructor() {
    queueMicrotask(() => this.reload());
  }

  ngAfterViewInit(): void {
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
    return Promise.all([this.api.gitStatus(ws), this.api.gitLog(ws, LOG_LIMIT).catch(() => null)])
      .then(([s, l]) => {
        if (!this.alive || seq !== this.seq) return;
        this.applyStatus(s);
        this.log.set(s && l ? l : { commits: [], total: 0 });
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

  /** Re-read the list, then commit the still-present checked files. */
  protected async doCommit(): Promise<void> {
    if (!this.canCommit()) return;
    this.error.set('');
    this.notice.set('');
    this.busy.set('commit');
    try {
      await this.reload();
      const present = new Set(this.files().map((f) => f.path));
      const paths = [...this.selection()].filter((p) => present.has(p));
      if (!paths.length) throw new Error('The selected files no longer have changes.');
      await this.api.gitCommit(this.workspaceId(), paths, this.message());
      this.message.set('');
      this.notice.set(`Committed ${paths.length} ${paths.length === 1 ? 'file' : 'files'}.`);
      this.changed.emit();
      await this.reload();
    } catch (e) {
      if (this.alive) this.error.set(errText(e));
    } finally {
      if (this.alive) this.busy.set(null);
    }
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
    if (e.target === this.el.nativeElement) this.close.emit();
  }

  /** Esc cancels a pending confirm, else closes; Tab cycles inside the dialog. */
  protected onKeydown(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (this.confirming()) this.confirming.set(false);
      else this.close.emit();
      return;
    }
    if (e.key !== 'Tab') return;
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
