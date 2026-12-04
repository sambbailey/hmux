import { ChangeDetectionStrategy, Component, DestroyRef, effect, inject, input, signal } from '@angular/core';
import { HmuxApi, TicketCommitsDto } from '../api.service';
import { ago } from '../notifications.service';
import { FileDiffsComponent } from './file-diffs.component';
import { FileView, fileRows } from './file-rows';
import { GitViewService } from '../git/git-view.service';

/** Commits opened on load (each is a git call); older ones start closed. */
const AUTO_OPEN = 10;

interface OpenCommit {
  files: FileView[] | null;
  error: string;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * A ticket's branch as a commit list: newest first, uncommitted work on top.
 * Commits (the newest ten) and their files start open, so the diffs read top to bottom.
 */
@Component({
  selector: 'hmx-ticket-commits',
  imports: [FileDiffsComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (error(); as e) {
      <div class="error" role="alert">{{ e }}</div>
    }
    @if (data(); as d) {
      @if (!d.commits.length && !d.uncommitted) {
        <div class="muted">No commits yet.</div>
      } @else {
        <div class="branch mono">
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><circle cx="3" cy="2.5" r="1.3"/><circle cx="3" cy="9.5" r="1.3"/><circle cx="9" cy="4.5" r="1.3"/><path d="M3 3.8v4.4M9 5.8c0 2-6 1-6 2.4"/></svg>
          @if (branch()) { <span class="name">{{ branch() }}</span> }
          <span>{{ d.commits.length }} {{ d.commits.length === 1 ? 'commit' : 'commits' }}</span>
        </div>
        <ol class="log">
          @if (d.uncommitted; as u) {
            <li class="commit">
              <span class="rail" aria-hidden="true"><span class="node live"></span><span class="line"></span></span>
              <div class="c-body">
                <div class="c-head"><span class="subject">Uncommitted changes</span><span class="when mono">now</span></div>
                <div class="c-meta mono">{{ u[0] }} {{ u[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ u[1] }}</span> <span class="del">−{{ u[2] }}</span></div>
              </div>
            </li>
          }
          @for (c of d.commits; track c.hash) {
            <li class="commit">
              <span class="rail" aria-hidden="true"><span class="node"></span><span class="line"></span></span>
              <div class="c-body">
                @if (compact()) {
                  <div class="c-head"><span class="subject">{{ c.subject }}</span><span class="when mono">{{ when(c.timeSecs) }}</span></div>
                  <div class="c-meta mono">
                    <span class="files-n">{{ c.files }} {{ c.files === 1 ? 'file' : 'files' }}</span>
                    <span class="add">+{{ c.additions }}</span> <span class="del">−{{ c.deletions }}</span>
                    <span class="sha">{{ c.short }}</span>
                  </div>
                } @else {
                <button type="button" class="c-toggle" [attr.aria-expanded]="!!open()[c.hash]" (click)="toggleCommit(c.hash)">
                  <span class="c-head"><span class="subject">{{ c.subject }}</span><span class="when mono">{{ when(c.timeSecs) }}</span></span>
                  <span class="c-meta mono">
                    <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M2.5 1.5L5.5 4 2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>
                    <span class="files-n">{{ c.files }} {{ c.files === 1 ? 'file' : 'files' }}</span>
                    <span class="add">+{{ c.additions }}</span> <span class="del">−{{ c.deletions }}</span>
                    <span class="sha">{{ c.short }}</span>
                  </span>
                </button>
                }
                @if (open()[c.hash]; as o) {
                  @if (o.error) {
                    <div class="files error" role="alert">{{ o.error }}</div>
                  } @else if (!o.files) {
                    <div class="files muted">Loading…</div>
                  } @else {
                    <hmx-file-diffs class="files" [files]="o.files" />
                  }
                }
              </div>
            </li>
          }
        </ol>
        @if (d.baseShort) {
          <div class="base"><span class="base-node" aria-hidden="true"></span>Branched at <span class="mono">{{ d.baseShort }}</span>@if (branch() && !compact()) {<button type="button" class="open-git" (click)="openInGit()">Open in Git ›</button>}</div>
        }
      }
    } @else if (!error()) {
      <div class="muted">Loading…</div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 14px; }
    button { font: inherit; color: inherit; cursor: default; text-align: left; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--font-mono); }
    .muted { color: var(--text-3); }
    .pad { padding: 6px 8px; }
    .error { color: var(--danger); overflow-wrap: anywhere; }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .branch { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .branch .name { color: var(--text); }
    .log { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; }
    .commit { display: grid; grid-template-columns: 14px minmax(0, 1fr); gap: 10px; }
    .rail { display: flex; flex-direction: column; align-items: center; }
    .node { flex: none; margin-top: 8px; width: 7px; height: 7px; border-radius: 50%; background: var(--text-3); }
    .node.live { background: var(--st-running); }
    .line { flex: 1; width: 1px; background: var(--hairline); }
    .c-body { min-width: 0; padding-bottom: 10px; }
    .c-toggle { display: flex; flex-direction: column; gap: 3px; width: 100%; margin: 0 -8px; padding: 3px 8px; border: 0; border-radius: 6px; background: transparent; box-sizing: content-box; }
    .c-toggle:hover, .c-toggle[aria-expanded='true'] { background: var(--hover); }
    .c-body > .c-head, .c-body > .c-meta { padding-top: 3px; }
    .c-head { display: flex; align-items: baseline; gap: 10px; }
    .subject { flex: 1; min-width: 0; color: var(--text); line-height: 1.45; overflow-wrap: anywhere; }
    .when { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .c-meta { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .c-toggle .chev { flex: none; margin-right: -2px; transition: transform 120ms var(--ease); }
    .c-toggle[aria-expanded='true'] .chev { transform: rotate(90deg); }
    .c-toggle:hover .files-n, .c-toggle[aria-expanded='true'] .files-n { color: var(--text-2); }
    .sha { margin-left: auto; }
    .files { margin-top: 6px; }
    div.files { padding: 6px 8px; border-radius: 8px; background: var(--hover); }
    .base { display: flex; align-items: center; gap: 10px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .base .mono { font-size: calc(11px * var(--text-scale, 1)); }
    .open-git { margin-left: auto; padding: 0; border: 0; background: none; color: var(--text-2); font: inherit; cursor: default; }
    .open-git:hover { color: var(--text); }
    .open-git:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    .base-node { width: 7px; height: 7px; margin: 0 3.5px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid var(--border); }
  `,
})
export class TicketCommitsComponent {
  private readonly api = inject(HmuxApi);
  private readonly gitView = inject(GitViewService);
  private readonly destroyRef = inject(DestroyRef);

  readonly workspaceId = input.required<string>();
  readonly ticketId = input.required<number>();
  /** The ticket's branch name, shown above the list. */
  readonly branch = input<string | null>(null);
  /** Just the list (no files or diffs): for the review panel, which shows the total diff. */
  readonly compact = input(false);
  /** Changes whenever the board row does, so the list refetches. */
  readonly version = input(0);

  protected readonly data = signal<TicketCommitsDto | null>(null);
  protected readonly error = signal('');
  protected readonly open = signal<Record<string, OpenCommit>>({});
  private seq = 0;
  private alive = true;
  /** Commits the owner closed; a refresh leaves them closed. */
  private readonly closedByUser = new Set<string>();

  constructor() {
    this.destroyRef.onDestroy(() => (this.alive = false));
    effect(() => {
      this.version();
      void this.load(this.workspaceId(), this.ticketId());
    });
  }

  private async load(ws: string, id: number): Promise<void> {
    const seq = ++this.seq;
    try {
      const d = await this.api.ticketCommits(ws, id);
      if (!this.alive || seq !== this.seq) return;
      this.data.set(d);
      this.error.set('');
      // Open by default, except commits the owner closed.
      for (const c of this.compact() ? [] : d.commits.slice(0, AUTO_OPEN)) {
        if (!this.open()[c.hash] && !this.closedByUser.has(c.hash)) void this.openCommit(c.hash);
      }
    } catch (e) {
      if (this.alive && seq === this.seq) this.error.set(errText(e));
    }
  }

  protected when(secs: number): string {
    return ago(secs * 1000, Date.now());
  }

  protected toggleCommit(hash: string): void {
    if (this.open()[hash]) {
      this.closedByUser.add(hash);
      this.open.update(({ [hash]: _, ...rest }) => rest);
      return;
    }
    this.closedByUser.delete(hash);
    void this.openCommit(hash);
  }

  private async openCommit(hash: string): Promise<void> {
    this.open.update((o) => ({ ...o, [hash]: { files: null, error: '' } }));
    try {
      const changes = await this.api.ticketCommitChanges(this.workspaceId(), this.ticketId(), hash);
      if (!this.alive || !this.open()[hash]) return;
      const files = changes.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) }));
      this.open.update((o) => ({ ...o, [hash]: { files, error: '' } }));
    } catch (e) {
      if (this.alive && this.open()[hash]) this.open.update((o) => ({ ...o, [hash]: { files: [], error: errText(e) } }));
    }
  }

  /** Show the Git view with this ticket's branch picked out. */
  protected openInGit(): void {
    this.gitView.show({ tab: 'history', branch: this.branch() });
  }
}
