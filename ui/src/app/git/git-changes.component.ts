import { ChangeDetectionStrategy, Component, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitFileDto, type GitStatusDto, type LastCommitDto, type TicketDto } from '../api.service';
import { commitLabel, defaultSelection } from '../git-panel';
import { GitFilesComponent, type ListFile } from './git-files.component';
import { ago } from '../notifications.service';
import { GitViewService } from './git-view.service';
import { ticketLabel } from '../board/ticket-card.component';

const POLL_MS = 30_000;

const LETTER: Record<GitFileDto['status'], string> = { modified: 'M', added: 'A', deleted: 'D', renamed: 'R', untracked: 'A', conflicted: '!' };

/** A working-tree file as the list shows it; untracked files read as added. */
export function listFile(f: GitFileDto): ListFile {
  return { path: f.path, status: LETTER[f.status], added: f.added, removed: f.removed, hint: f.status === 'untracked' ? 'Untracked' : f.status === 'conflicted' ? 'Conflicted' : f.status === 'renamed' && f.origPath ? 'Renamed from ' + f.origPath : '' };
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The uncommitted row's detail on the Git screen: changed files grouped by
 * folder with checkboxes and +/−, each asking to open its diff wide; a message box with
 * ✻ Write with Claude; the Commit split button (Commit, Commit and push,
 * Amend last); and the last commit with Undo (then Redo).
 */
@Component({
  selector: 'hmx-git-changes',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GitFilesComponent],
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
      @if (grouping() === 'tracked') {
        @if (trackedFiles().length) {
          <hmx-git-files label="Tracked" [flat]="true" [files]="trackedFiles()" [checks]="selection()" [selected]="selected()" (open)="open.emit($event)" (toggle)="toggle($event.paths, $event.on)" />
        }
        @if (untrackedFiles().length) {
          <hmx-git-files label="Untracked" [flat]="true" [files]="untrackedFiles()" [checks]="selection()" [selected]="selected()" (open)="open.emit($event)" (toggle)="toggle($event.paths, $event.on)" />
        }
      } @else if (files().length) {
        <hmx-git-files label="Changes" [files]="listFiles()" [checks]="selection()" [selected]="selected()" (open)="open.emit($event)" (toggle)="toggle($event.paths, $event.on)" />
      }
    </div>
    <form class="commit" (submit)="$event.preventDefault(); doCommit()">
      @if (!loaded() && !amending()) {
        <!-- Nothing until the first status: a clean repo must not flash the message box. -->
      } @else if (clean()) {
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
        <button type="button" class="claude" [disabled]="!writing() && (!claude() || !selection().size)" [attr.aria-label]="claudeLabel()" [title]="claudeTitle()" (click)="writing() ? stopWriting() : writeMessage()">✻</button>
      </div>
      <div class="split">
        <button type="submit" class="hmx-gbtn primary main" [disabled]="!canCommit()">
          {{ amending() ? amendText() : commitText() }}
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
    .files { flex: 1; min-height: 0; overflow: auto; padding: 2px 2px 4px; }
    input[type='checkbox'] { flex: none; margin: 0; accent-color: var(--text-2); }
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
  /** Claude is added: it writes the messages. */
  readonly claude = input(true);
  /** A commit, amend, undo, redo or push succeeded. */
  readonly changed = output<void>();
  readonly openTicket = output<number>();
  /** The file whose diff is open (highlighted in the list). */
  readonly selected = input<string | null>(null);
  /** A file was clicked: open its diff. */
  readonly open = output<string>();
  /** `tracked`: Tracked and Untracked lists by path (the Git pane); `folder`: one list by folder. */
  readonly grouping = input<'folder' | 'tracked'>('folder');

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);

  protected readonly loaded = signal(false);
  /** Loading… shows only after 300 ms. */
  protected readonly slow = signal(false);
  /** Loaded with nothing changed (and no amend under way): no message box or Commit. */
  protected readonly clean = computed(() => this.loaded() && !!this.status() && !this.loadError() && !this.files().length && !this.amending());
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly selection = signal<Set<string>>(new Set());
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
  protected readonly listFiles = computed<ListFile[]>(() => this.files().map(listFile));
  protected readonly trackedFiles = computed<ListFile[]>(() => this.files().filter((f) => f.tracked).map(listFile));
  protected readonly untrackedFiles = computed<ListFile[]>(() => this.files().filter((f) => !f.tracked).map(listFile));
  protected readonly claudeTitle = computed(() =>
    !this.claude() && !this.writing() ? 'Needs Claude. Add it in Settings › Agents' : this.selection().size ? this.claudeLabel() : 'Check some files first',
  );
  protected readonly claudeLabel = computed(() => (this.writing() ? 'Writing… Esc to stop' : this.message().trim() ? 'Rewrite with Claude' : 'Write with Claude'));
  protected readonly commitText = computed(() => commitLabel(this.selection().size));
  protected readonly canCommitPlain = computed(() => !!this.message().trim() && this.selection().size > 0 && !this.svc.busy() && !this.writing());
  protected readonly canAmendLast = computed(() => {
    const l = this.last();
    return !!l && !l.pushed && !l.sent && !l.merge && !this.svc.busy();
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
    return !l ? 'No commit yet' : l.pushed ? 'Already pushed' : l.sent ? 'Already sent to the linked remote' : l.merge ? 'The last commit is a merge' : 'Fold the checked files and a new message into ' + l.short;
  });
  private readonly ticketByBranch = computed(() => new Map(this.tickets().filter((t) => t.branch).map((t) => [t.branch!, t])));

  private known = new Set<string>();
  private seq = 0;
  private writeSeq = 0;
  private inflight = false;
  private again = false;
  private alive = true;
  private readonly timer = setInterval(() => this.reload(), POLL_MS);
  private readonly slowTimer = setTimeout(() => this.slow.set(true), 300);

  constructor() {
    // Start from the status the title bar already has, so the list and commit box
    // show at once; then load now, and again on a fetch, pull, push or switch elsewhere.
    let seededWs: string | null = null;
    effect(() => {
      const ws = this.workspaceId();
      this.svc.tick();
      untracked(() => {
        if (ws !== seededWs) {
          seededWs = ws;
          const cached = this.svc.cachedStatus(ws);
          if (cached !== undefined) {
            this.applyStatus(cached);
            this.loaded.set(true);
          }
          const last = this.svc.cachedLast(ws);
          if (last !== undefined && cached) this.last.set(last);
        }
        void this.reload();
      });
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

  protected toggle(paths: string[], on: boolean): void {
    this.selection.update((s) => {
      const n = new Set(s);
      for (const p of paths) {
        if (on) n.add(p);
        else n.delete(p);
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
        this.svc.putStatus(ws, s);
        this.svc.putLast(ws, s ? last : null);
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
    const context = t ? `This work is for ticket ${ticketLabel(t)}: ${t.title}` : null;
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
