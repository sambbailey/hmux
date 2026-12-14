import { ChangeDetectionStrategy, Component, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitFileDiffDto, type GitFileDto, type GitStatusDto, type LastCommitDto, type TicketDto } from '../api.service';
import { DiffRowsComponent } from '../board/file-diffs.component';
import { DiffRow, lineDiff } from '../diff';
import { commitLabel, defaultSelection, groupFiles, totals } from '../git-panel';
import { ago } from '../notifications.service';
import { GitViewService } from './git-view.service';

const POLL_MS = 30_000;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Diff rows for an uncommitted file (a deleted file shows all its old lines). */
function diffRows(d: GitFileDiffDto): DiffRow[] {
  if (d.binary || d.tooLarge) return [];
  if (d.newText === null) {
    if (d.oldText === null) return [];
    const lines = d.oldText.split('\n');
    if (lines.at(-1) === '') lines.pop();
    return lines.map((text, i) => ({ kind: 'del' as const, no: i + 1, text }));
  }
  const rows = lineDiff(d.oldText, d.newText);
  return d.oldText === null && rows.at(-1)?.kind === 'add' && rows.at(-1)!.text === '' ? rows.slice(0, -1) : rows;
}

/**
 * The uncommitted row's detail on the Git screen: Tracked and Untracked files
 * with checkboxes and +/−, each opening its diff inline; a message box with
 * ✻ Write with Claude; the Commit split button (Commit, Commit and push,
 * Amend last); and the last commit with Undo (then Redo).
 */
@Component({
  selector: 'hmx-git-changes',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [DiffRowsComponent],
  host: {
    '(keydown.escape)': 'onEscape($event)',
    '(window:focus)': 'reload()',
    '(document:pointerdown)': 'onDocPointer($event)',
  },
  template: `
    <div class="files">
      @if (!loaded() && slow()) {
        <div class="note">Loading…</div>
      }
      @if (loadError(); as e) {
        <div class="note err" [title]="e">{{ e }}</div>
      }
      @for (g of groups(); track g.id) {
        @if (g.files.length) {
          <label class="ghead">
            <input type="checkbox" class="gbox" [attr.data-group]="g.id" [checked]="groupState(g.files) === 'all'" [indeterminate]="groupState(g.files) === 'some'" [attr.aria-label]="'Select all ' + g.label.toLowerCase() + ' files'" (change)="toggleGroup(g.files, $any($event.target).checked)" />
            <span>{{ g.label }}</span>
            <span class="mono dim">{{ g.files.length }}</span>
            <span class="sp"></span>
            @if (g.id === 'tracked') {
              <span class="mono add">+{{ sum().added }}</span><span class="mono del">−{{ sum().removed }}</span>
            }
          </label>
          @for (f of g.files; track f.path) {
            <div class="file" [class.open]="diffPath() === f.path">
              <input type="checkbox" class="fbox" [checked]="selection().has(f.path)" [attr.aria-label]="'Include ' + f.path" (change)="toggleFile(f.path, $any($event.target).checked)" />
              <button type="button" class="fbtn" [attr.aria-expanded]="diffPath() === f.path" [title]="f.path" (click)="toggleDiff(f)">
                <span class="p"><bdi>@if (f.dir) {<em>{{ f.dir }}/</em>}{{ f.name }}</bdi></span>
                @if (f.status === 'conflicted') { <span class="mono del">!</span> }
                <span class="sp"></span>
                @if (f.added !== null && f.removed !== null) {
                  <span class="mono add">+{{ f.added }}</span><span class="mono del">−{{ f.removed }}</span>
                }
              </button>
            </div>
            @if (diffPath() === f.path) {
              <div class="fdiff" aria-live="polite">
                @if (diffError(); as e) {
                  <div class="note">{{ e }}</div>
                } @else if (diff(); as d) {
                  @if (d.binary) {
                    <div class="note">Binary file.</div>
                  } @else if (d.tooLarge) {
                    <div class="note">Too large to show.</div>
                  } @else {
                    <hmx-diff-rows [rows]="rows()" />
                  }
                } @else {
                  <div class="note">Loading…</div>
                }
              </div>
            }
          }
        }
      }
    </div>
    <form class="commit" (submit)="$event.preventDefault(); doCommit()">
      @if (clean()) {
        <div class="note clean">Nothing to commit</div>
      } @else {
      <div class="msgbox" [class.writing]="writing()">
        @if (writing()) {
          <div class="shim" role="status" aria-label="Claude is writing a commit message"><i></i><i></i></div>
        }
        <textarea
          class="msg"
          rows="3"
          [attr.placeholder]="amending() ? 'Message for the amended commit' : 'Message'"
          aria-label="Commit message"
          spellcheck="false"
          [hidden]="writing()"
          [value]="message()"
          (input)="message.set($any($event.target).value)"
          (keydown.meta.enter)="$event.preventDefault(); doCommit($any($event).shiftKey)"
          (keydown.control.enter)="$event.preventDefault(); doCommit($any($event).shiftKey)"
        ></textarea>
        <button type="button" class="claude" [disabled]="!writing() && !selection().size" [attr.aria-label]="claudeLabel()" [title]="selection().size ? claudeLabel() : 'Check some files first'" (click)="writing() ? stopWriting() : writeMessage()">✻</button>
      </div>
      <div class="split">
        <button type="submit" class="hmx-gbtn primary main" [disabled]="!canCommit()">
          {{ svc.busy() === 'commit' ? (amending() ? 'Amending…' : 'Committing…') : amending() ? amendText() : commitText() }}
        </button>
        <button type="button" class="hmx-gbtn primary more" aria-label="More ways to commit" aria-haspopup="menu" [attr.aria-expanded]="commitMenu()" [disabled]="!canOpenMenu()" (click)="commitMenu.set(!commitMenu())">
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 4.5l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
        @if (commitMenu()) {
          <div class="hmx-pop up cmenu" role="menu">
            <button type="button" role="menuitem" class="mi" [disabled]="!amending() && !canCommitPlain()" (click)="amending() ? pickMode('commit') : doCommit()">Commit<span class="h mono">⌘↩</span></button>
            <button type="button" role="menuitem" class="mi" [disabled]="!canCommitPlain()" (click)="commitMenu.set(false); doCommit(true)">Commit and push<span class="h mono">⇧⌘↩</span></button>
            <div class="msep"></div>
            <button type="button" role="menuitem" class="mi" [disabled]="!canAmendLast()" [title]="amendTitle()" (click)="pickMode('amend')">Amend last commit<span class="h mono">{{ last()?.short }}</span></button>
          </div>
        }
      </div>
      }
      @if (amending()) {
        <button type="button" class="link" (click)="pickMode('commit')">Cancel amend</button>
      }
      @if (!redoShown() && last(); as l) {
        <div class="last">
          <span class="t" [title]="l.message">Last: {{ l.subject }} · <span class="mono">{{ l.short }}</span> · {{ l.pushed ? 'pushed' : when(l.timeSecs) }}</span>
          @if (clean() && canAmendLast()) {
            <button type="button" class="link" title="Change the last commit's message" (click)="pickMode('amend')">Amend last</button>
          }
          @if (l.undoable) {
            <button type="button" class="link" [disabled]="!!svc.busy()" title="Take this commit back; its changes stay in your files" (click)="undo()">Undo</button>
          }
        </div>
      }
    </form>
  `,
  styles: `
    :host { flex: 1; min-height: 0; display: flex; flex-direction: column; }
    button, input, textarea { font: inherit; color: inherit; }
    button { cursor: default; }
    :is(button, input, textarea):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); }
    .dim { color: var(--text-3); }
    .add { color: var(--diff-add-fg); } .del { color: var(--diff-del-fg); }
    .sp { flex: 1; }
    .note { padding: 8px 6px; color: var(--text-3); }
    .note.clean { padding: 2px 0; }
    .note.err { color: var(--danger); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .files { flex: 1; min-height: 0; overflow: auto; padding: 10px 10px 4px; }
    .ghead, .file { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 6px; border-radius: 6px; font-size: calc(12px * var(--text-scale, 1)); }
    .ghead { color: var(--text-2); font-weight: 500; }
    .ghead .mono { font-weight: 400; }
    .file { padding-left: 22px; color: var(--text-2); }
    .file:hover { background: var(--hover-strong); }
    .file.open { background: var(--selected); color: var(--text); }
    input[type='checkbox'] { flex: none; margin: 0; accent-color: var(--text-2); }
    .fbtn { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0; border: 0; background: none; text-align: left; }
    .p { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; }
    .p em { font-style: normal; color: var(--text-3); }
    .fdiff { margin: 2px 0 8px 22px; }
    .commit { flex: none; display: flex; flex-direction: column; gap: 8px; padding: 10px; border-top: 1px solid var(--hairline); }
    .msgbox { position: relative; border: 1px solid var(--border); border-radius: 8px; background: var(--input-bg); }
    .msgbox:focus-within { border-color: var(--focus-border); }
    .msg { display: block; box-sizing: border-box; width: 100%; min-height: 72px; resize: none; padding: 8px 34px 8px 10px; border: 0; background: transparent; color: var(--text); font-size: calc(12.5px * var(--text-scale, 1)); }
    .msg:focus-visible { outline: none; }
    .msg::placeholder { color: var(--text-3); }
    .claude { position: absolute; top: 6px; right: 6px; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--brand-claude); font-size: calc(14px * var(--text-scale, 1)); }
    .claude:hover:not(:disabled) { background: var(--hover-strong); }
    .claude:disabled { opacity: 0.4; }
    .writing .claude { animation: spin 1.2s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    .shim { display: flex; flex-direction: column; gap: 10px; padding: 14px 40px 8px 10px; min-height: 72px; box-sizing: border-box; }
    .shim i { display: block; height: 9px; border-radius: 4px; background: linear-gradient(90deg, var(--hover), var(--selected), var(--hover)); background-size: 200% 100%; animation: shim 1.2s linear infinite; }
    .shim i:first-child { width: 80%; } .shim i:last-child { width: 55%; }
    @keyframes shim { from { background-position: 100% 0; } to { background-position: -100% 0; } }
    @media (prefers-reduced-motion: reduce) { .shim i, .writing .claude { animation: none; } }
    .split { position: relative; display: flex; }
    .split .hmx-gbtn { height: 30px; }
    .split .main { flex: 1; border-radius: 6px 0 0 6px; }
    .split .more { display: grid; place-items: center; width: 30px; padding: 0; border-radius: 0 6px 6px 0; border-left: 1px solid color-mix(in srgb, var(--primary-fg) 18%, transparent); }
    .cmenu { position: absolute; right: 0; bottom: calc(100% + 6px); min-width: 230px; padding: 4px; z-index: 5; display: flex; flex-direction: column; }
    .mi { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); text-align: left; font-size: calc(12.5px * var(--text-scale, 1)); }
    .mi:hover:not(:disabled) { background: var(--hover-strong); color: var(--text); }
    .mi:disabled { opacity: 0.45; }
    .mi .h { margin-left: auto; color: var(--text-3); }
    .msep { height: 1px; margin: 4px 6px; background: var(--hairline); }
    .link { align-self: flex-start; padding: 0 6px; border: 0; border-radius: 6px; background: none; color: var(--text-2); line-height: 20px; font-size: calc(11.5px * var(--text-scale, 1)); }
    .link:hover:not(:disabled) { background: var(--hover-strong); color: var(--text); }
    .last { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .last .t { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .last .link { align-self: center; }
  `,
})
export class GitChangesComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** A commit, amend, undo, redo or push succeeded. */
  readonly changed = output<void>();
  readonly openTicket = output<number>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);

  protected readonly loaded = signal(false);
  /** Loading… shows only after 300 ms. */
  protected readonly slow = signal(false);
  /** Loaded with nothing changed (and no amend under way): no message box or Commit. */
  protected readonly clean = computed(() => this.loaded() && !!this.status() && !this.loadError() && !this.files().length && !this.amending());
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly selection = signal<Set<string>>(new Set());
  protected readonly diffPath = signal<string | null>(null);
  protected readonly diff = signal<GitFileDiffDto | null>(null);
  protected readonly diffError = signal('');
  /** A background refresh failed; shown in the pane, never in the strip. */
  protected readonly loadError = signal('');
  /** The Undid note with Redo is up, so the Last row steps aside. */
  protected readonly redoShown = computed(() => !!this.svc.undone() && this.svc.note()?.action?.label === 'Redo');
  private lastUndone = '';
  protected readonly message = signal('');
  protected readonly last = signal<LastCommitDto | null>(null);
  protected readonly mode = signal<'commit' | 'amend'>('commit');
  protected readonly amending = computed(() => this.mode() === 'amend');
  protected readonly commitMenu = signal(false);
  protected readonly writing = signal(false);
  protected readonly tickets = signal<TicketDto[]>([]);

  protected readonly files = computed(() => this.status()?.files ?? []);
  protected readonly groups = computed(() => {
    const g = groupFiles(this.files());
    return [
      { id: 'tracked', label: 'Tracked', files: g.tracked },
      { id: 'untracked', label: 'Untracked', files: g.untracked },
    ];
  });
  protected readonly sum = computed(() => totals(this.files().filter((f) => f.tracked)));
  protected readonly rows = computed<DiffRow[]>(() => {
    const d = this.diff();
    return d ? diffRows(d) : [];
  });
  protected readonly claudeLabel = computed(() => (this.writing() ? 'Writing… Esc to stop' : this.message().trim() ? 'Rewrite with Claude' : 'Write with Claude'));
  protected readonly commitText = computed(() => commitLabel(this.selection().size));
  protected readonly canCommitPlain = computed(() => !!this.message().trim() && this.selection().size > 0 && !this.svc.busy() && !this.writing());
  protected readonly canAmendLast = computed(() => {
    const l = this.last();
    return !!l && !l.pushed && !l.merge && !this.svc.busy();
  });
  /** The commit menu opens only when one of its choices can be taken. */
  protected readonly canOpenMenu = computed(() => !this.svc.busy() && (this.amending() || this.canCommitPlain() || this.canAmendLast()));
  protected readonly canCommit = computed(() => (this.amending() ? !!this.message().trim() && this.canAmendLast() && !this.writing() : this.canCommitPlain()));
  protected readonly amendText = computed(() => {
    const n = this.selection().size;
    return n ? `Amend with ${n} ${n === 1 ? 'file' : 'files'}` : 'Amend message';
  });
  protected readonly amendTitle = computed(() => {
    const l = this.last();
    return !l ? 'No commit yet' : l.pushed ? 'Already pushed' : l.merge ? 'The last commit is a merge' : 'Fold the checked files and a new message into ' + l.short;
  });
  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));

  private known = new Set<string>();
  private seq = 0;
  private diffSeq = 0;
  private writeSeq = 0;
  private inflight = false;
  private again = false;
  private alive = true;
  private readonly timer = setInterval(() => this.reload(), POLL_MS);
  private readonly slowTimer = setTimeout(() => this.slow.set(true), 300);

  constructor() {
    // Load now, and again on a fetch, pull, push or switch elsewhere.
    effect(() => {
      this.workspaceId();
      this.svc.tick();
      untracked(() => void this.reload());
    });
    // Redo (from the strip) clears the message the undo had filled in.
    let prevUndone = this.svc.undone();
    effect(() => {
      const u = this.svc.undone();
      untracked(() => {
        if (prevUndone && !u && this.message() === prevUndone.message) this.message.set('');
        prevUndone = u;
      });
    });
    // An undo from the top bar: the commit message comes back, ready to edit.
    effect(() => {
      const u = this.svc.undone();
      untracked(() => {
        if (!u) {
          this.lastUndone = '';
          return;
        }
        if (u.hash === this.lastUndone) return;
        this.lastUndone = u.hash;
        if (!this.message().trim()) this.message.set(u.message);
        this.mode.set('commit');
        // Like the pane's own Undo: reload (`known` is stale), then re-check the undone files.
        void this.reload().then(() => {
          if (!this.alive) return;
          this.selection.update((cur) => new Set([...cur, ...u.paths.filter((p) => this.known.has(p))]));
        });
      });
    });
    queueMicrotask(() => {
      Promise.resolve()
        .then(() => this.api.boardState(this.workspaceId()))
        .then(
          (b) => this.alive && this.tickets.set(b.tickets),
          () => {},
        );
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
    clearInterval(this.timer);
    clearTimeout(this.slowTimer);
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

  /** Refresh status and the last commit; one request at a time. */
  reload(): Promise<void> {
    if (this.inflight) {
      this.again = true;
      return Promise.resolve();
    }
    this.inflight = true;
    const ws = this.workspaceId();
    const seq = ++this.seq;
    return Promise.all([this.api.gitStatus(ws), this.api.gitLastCommit ? this.api.gitLastCommit(ws).catch(() => null) : Promise.resolve(null)])
      .then(([s, last]) => {
        if (!this.alive || seq !== this.seq) return;
        this.applyStatus(s);
        this.loadError.set('');
        this.last.set(s ? last : null);
        if (this.amending() && !this.canAmendLast() && !this.svc.busy()) this.mode.set('commit');
      })
      .catch((e) => {
        if (this.alive) this.loadError.set(errText(e));
      })
      .finally(() => {
        this.inflight = false;
        if (!this.alive) return;
        this.loaded.set(true);
        if (this.again) {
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

  /** Open a file's diff under its row (one at a time); clicking it again closes it. */
  protected toggleDiff(f: GitFileDto): void {
    const seq = ++this.diffSeq;
    this.diff.set(null);
    this.diffError.set('');
    if (this.diffPath() === f.path) {
      this.diffPath.set(null);
      return;
    }
    this.diffPath.set(f.path);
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
    this.svc.dismiss();
    this.commitMenu.set(false);
    this.svc.busy.set('commit');
    const amend = this.amending();
    try {
      await this.reload();
      const present = new Set(this.files().map((f) => f.path));
      const paths = [...this.selection()].filter((p) => present.has(p));
      if (amend) {
        const l = this.last();
        await this.api.gitAmend(this.workspaceId(), paths, this.message());
        this.svc.say(`Amended ${l?.short ?? 'the last commit'}.`);
        this.mode.set('commit');
      } else {
        if (!paths.length) throw new Error('The selected files no longer have changes.');
        await this.api.gitCommit(this.workspaceId(), paths, this.message());
        this.svc.say(`Committed ${paths.length} ${paths.length === 1 ? 'file' : 'files'}.`);
      }
      this.message.set('');
      this.svc.undone.set(null);
      void this.svc.refreshLast(this.workspaceId());
      this.changed.emit();
    } catch (e) {
      if (this.alive) this.svc.fail(errText(e));
      return;
    } finally {
      this.svc.busy.set(null);
    }
    await this.reload();
    if (!push || !this.alive) return;
    try {
      const r = await this.svc.push(this.workspaceId());
      this.svc.say(`Committed and pushed ${r.pushed} ${r.pushed === 1 ? 'commit' : 'commits'} to ${r.upstream}.`);
      this.changed.emit();
    } catch (e) {
      if (this.alive) this.svc.fail(errText(e));
    }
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
    this.writing.set(true);
    try {
      const m = await this.api.gitSuggestMessage(this.workspaceId(), paths, context);
      if (this.alive && seq === this.writeSeq) this.message.set(m);
    } catch (e) {
      if (this.alive && seq === this.writeSeq) this.svc.fail(errText(e));
    } finally {
      if (this.alive && seq === this.writeSeq) this.writing.set(false);
    }
  }

  protected stopWriting(): void {
    this.writeSeq++;
    this.writing.set(false);
  }

  protected async undo(): Promise<void> {
    if (!this.last()?.undoable || this.svc.busy()) return;
    const r = await this.svc.undoLast(this.workspaceId());
    if (!r || !this.alive) return;
    if (!this.message().trim()) this.message.set(r.message);
    this.mode.set('commit');
    await this.reload();
    this.selection.update((cur) => new Set([...cur, ...r.paths.filter((p) => this.known.has(p))]));
    this.changed.emit();
  }

  /** Clicks outside close the commit menu. */
  protected onDocPointer(e: Event): void {
    const t = e.target as Element | null;
    if (this.commitMenu() && !t?.closest?.('.split')) this.commitMenu.set(false);
  }

  /** Esc closes the commit menu, or stops Claude writing; otherwise it falls through (closes Git). */
  protected onEscape(e: Event): void {
    if (this.commitMenu()) this.commitMenu.set(false);
    else if (this.writing()) this.stopWriting();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
}
