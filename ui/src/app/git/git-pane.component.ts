import { ChangeDetectionStrategy, Component, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitCommitDto, type GitStatusDto } from '../api.service';
import { pushLabel } from '../git-panel';
import { ago } from '../notifications.service';
import { GitBranchPickerComponent } from './git-branch-picker.component';
import { GitChangesComponent } from './git-changes.component';
import { GitStripComponent } from './git-strip.component';
import { GitViewService } from './git-view.service';
import { MachineNameComponent } from '../machine-name.component';

const POLL_MS = 30_000;
const LOG_LIMIT = 100;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** "2h ago", "just now": a commit's age in the History list. */
export function commitAge(secs: number, now: number): string {
  const s = ago(secs * 1000, now);
  return s === 'now' ? 'just now' : s + ' ago';
}

/** Initials for an author's avatar: "Sam Bailey" → "SB", "duncan" → "D". */
export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  return parts
    .slice(0, 2)
    .map((p) => p[0]!.toUpperCase())
    .join('');
}

/**
 * The Git side pane beside the tabs: Changes (the uncommitted files, Tracked and
 * Untracked, with the commit box) and History (the branch's commits). The branch
 * row on top fetches and pushes. A file click shows its diff over the tabs; a
 * commit click shows the whole commit there.
 */
@Component({
  selector: 'hmx-git-pane',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MachineNameComponent, GitBranchPickerComponent, GitChangesComponent, GitStripComponent],
  host: { '(window:focus)': 'reload()', 'aria-label': 'Git', role: 'complementary' },
  template: `
    <div class="tabs" role="tablist" aria-label="Git">
      <button type="button" role="tab" class="tab" [class.on]="tab() === 'changes'" [attr.aria-selected]="tab() === 'changes'" (click)="tab.set('changes')">
        Changes
        @if (fileCount()) {
          <span class="n mono">{{ fileCount() }}</span>
        }
      </button>
      <button type="button" role="tab" class="tab" [class.on]="tab() === 'history'" [attr.aria-selected]="tab() === 'history'" (click)="tab.set('history')">History</button>
    </div>
    @if (status(); as s) {
      <div class="branch">
        <hmx-machine-name [workspaceId]="workspaceId()" />
        <button type="button" class="brbtn" [class.open]="picking()" aria-haspopup="dialog" [attr.aria-expanded]="picking()" [attr.aria-label]="'Branch ' + s.branch + ': switch or create'" (click)="picking.set(!picking())">
        <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden="true" class="bi"><circle cx="4.5" cy="3.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="4.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="11.5" cy="5.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M4.5 5.1v5.8M11.5 7.1c0 3-7 2-7 3.8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
        <span class="bn mono">{{ s.branch }}</span>
        <svg class="chev" width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 4.5l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
        @if (picking()) {
          <hmx-git-branch-picker [workspaceId]="workspaceId()" [current]="s.branch" (closed)="picking.set(false)" />
        }
        @if (s.ahead) {
          <span class="ab mono" [title]="s.ahead + ' to push'">↑{{ s.ahead }}</span>
        }
        @if (s.behind) {
          <span class="ab mono" [title]="s.behind + ' to pull'">↓{{ s.behind }}</span>
        }
        <span class="sp"></span>
        <button type="button" class="hmx-gbtn sm" [class.spin]="svc.fetching()" [disabled]="svc.fetching()" title="Fetch from the remotes" (click)="fetch()">
          <svg width="11" height="11" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 2.5v3h-3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
          Fetch
        </button>
        @if (push(); as p) {
          @if (p.enabled) {
            <button type="button" class="hmx-gbtn sm" [disabled]="!!svc.busy()" (click)="doPush()">{{ p.text }}</button>
          }
        }
      </div>
    }
    @if (svc.note()) {
      <hmx-git-strip />
    }
    @if (tab() === 'changes') {
      <hmx-git-changes [workspaceId]="workspaceId()" [claude]="claude()" grouping="tracked" [selected]="openPath()" (open)="openFile.emit($event)" (changed)="onChanged()" (openTicket)="openTicket.emit($event)" />
    } @else {
      <div class="log" role="list">
        @if (logError(); as e) {
          <div class="note err" [title]="e">{{ e }}</div>
        }
        @for (c of commits(); track c.hash; let i = $index) {
          <button type="button" role="listitem" class="commit" [class.sel]="c.hash === openHash()" [attr.aria-current]="c.hash === openHash()" (click)="openCommit.emit(c)">
            <span class="subj">
              <span class="st">{{ c.subject }}</span>
              @if (i < unpushed()) {
                <span class="up mono" title="Not pushed">↑</span>
              }
            </span>
            <span class="meta">
              <span class="av" aria-hidden="true">{{ initials(c.author) }}</span>
              <span class="au">{{ c.author }}</span>
              <span>·</span><span>{{ age(c.timeSecs) }}</span>
              <span>·</span><span class="mono">{{ c.short }}</span>
            </span>
          </button>
        }
        @if (total() > commits().length) {
          <div class="more">{{ commits().length }} of {{ total() }} · <button type="button" class="link" (click)="openGit.emit(null)">Open Git</button></div>
        }
      </div>
    }
  `,
  styles: `
    :host { flex: none; width: 340px; min-height: 0; display: flex; flex-direction: column; background: var(--sidebar-bg); border-left: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .mono { font-family: var(--font-mono); font-size: calc(11px * var(--text-scale, 1)); }
    .sp { flex: 1; }
    .tabs { flex: none; display: flex; gap: 4px; padding: 6px; border-bottom: 1px solid var(--hairline); }
    .tab { flex: 1; height: 28px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-weight: 500; }
    .tab:hover { color: var(--text-2); }
    .tab.on { background: var(--selected); color: var(--text); }
    .tab .n { color: var(--text-3); font-weight: 400; }
    .branch { position: relative; flex: none; display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 10px 0 6px; }
    .brbtn { min-width: 0; display: flex; align-items: center; gap: 7px; height: 28px; padding: 0 8px 0 6px; border: 0; border-radius: 6px; background: transparent; }
    .brbtn:hover, .brbtn.open { background: var(--selected); }
    .chev { flex: none; color: var(--text-3); }
    .bi { flex: none; color: var(--icon-dim); }
    .bn { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); font-size: calc(12px * var(--text-scale, 1)); }
    .ab { flex: none; color: var(--text-3); }
    .sm { height: 26px; padding: 0 10px; display: flex; align-items: center; gap: 6px; }
    .spin svg { animation: spin 1s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    @media (prefers-reduced-motion: reduce) { .spin svg { animation: none; } }
    .log { flex: 1; min-height: 0; overflow: auto; padding: 4px 6px; display: flex; flex-direction: column; }
    .commit { flex: none; display: flex; flex-direction: column; justify-content: center; gap: 3px; min-height: 48px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; text-align: left; }
    .commit:hover { background: var(--hover-strong); }
    .commit.sel { background: var(--selected); }
    .commit.sel .st { color: var(--text); }
    .subj { display: flex; align-items: center; gap: 6px; width: 100%; min-width: 0; }
    .st { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .commit:hover .st { color: var(--text); }
    .up { flex: none; color: var(--text-3); }
    .meta { display: flex; align-items: center; gap: 6px; min-width: 0; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); white-space: nowrap; }
    .au { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .av { flex: none; width: 14px; height: 14px; border-radius: 50%; display: grid; place-items: center; background: var(--surface); box-shadow: inset 0 0 0 1px var(--border); color: var(--text-2); font-size: 8px; font-weight: 600; }
    .note { padding: 8px; color: var(--text-3); }
    .note.err { color: var(--danger); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .more { padding: 10px 8px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); text-align: center; }
    .link { padding: 0; border: 0; background: none; color: var(--text-2); text-decoration: underline; text-underline-offset: 2px; }
  `,
})
export class GitPaneComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Claude is added. */
  readonly claude = input(true);
  /** Open the full Git view (a commit hash when one was clicked). */
  readonly openGit = output<string | null>();
  readonly openTicket = output<number>();
  /** A changed file was clicked: show its diff. */
  readonly openFile = output<string>();
  /** A History commit was clicked: show the whole commit. */
  readonly openCommit = output<GitCommitDto>();
  /** The commit showing over the tabs (highlighted). */
  readonly openHash = input<string | null>(null);
  /** The file whose diff is showing (highlighted). */
  readonly openPath = input<string | null>(null);
  /** A commit, push or fetch here changed the repo. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);

  readonly tab = signal<'changes' | 'history'>('changes');
  /** The branch picker is open. */
  protected readonly picking = signal(false);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly commits = signal<GitCommitDto[]>([]);
  protected readonly total = signal(0);
  protected readonly logError = signal('');
  protected readonly fileCount = computed(() => this.status()?.files.length ?? 0);
  protected readonly push = computed(() => {
    const s = this.status();
    return s ? pushLabel(s) : null;
  });
  /** The newest `ahead` commits are not on the upstream yet. */
  protected readonly unpushed = computed(() => {
    const s = this.status();
    return s?.upstream ? s.ahead : 0;
  });
  protected readonly initials = initials;

  private alive = true;
  private seq = 0;
  private readonly timer = setInterval(() => void this.reload(), POLL_MS);

  constructor() {
    // Open with what is already known (the title bar keeps status fresh, history
    // from last time); then load now, and again after a commit, fetch, pull, push or switch.
    let seededWs: string | null = null;
    effect(() => {
      const ws = this.workspaceId();
      this.svc.tick();
      untracked(() => {
        if (ws !== seededWs) {
          seededWs = ws;
          const s = this.svc.cachedStatus(ws);
          if (s !== undefined) this.status.set(s);
          const l = this.svc.cachedLog(ws);
          if (l) {
            this.commits.set(l.commits);
            this.total.set(l.total);
          }
        }
        void this.reload();
      });
    });
  }

  ngOnDestroy(): void {
    this.alive = false;
    clearInterval(this.timer);
  }

  protected age(secs: number): string {
    return commitAge(secs, Date.now());
  }

  reload(): Promise<void> {
    const ws = this.workspaceId();
    const seq = ++this.seq;
    return Promise.all([
      // A failed refresh keeps what is shown (undefined), rather than blanking the pane.
      this.api.gitStatus(ws).catch(() => undefined),
      this.api.gitBranchLog(ws, LOG_LIMIT).then(
        (l) => ({ ok: true as const, l }),
        (e) => ({ ok: false as const, e }),
      ),
    ]).then(([s, log]) => {
      if (!this.alive || seq !== this.seq) return;
      if (s !== undefined) {
        this.svc.putStatus(ws, s);
        this.status.set(s);
      }
      if (log.ok) {
        this.svc.putLog(ws, log.l);
        this.commits.set(log.l.commits);
        this.total.set(log.l.total);
        this.logError.set('');
      } else this.logError.set(errText(log.e));
    });
  }

  protected onChanged(): void {
    this.changed.emit();
    void this.reload();
  }

  protected async fetch(): Promise<void> {
    try {
      await this.svc.fetch(this.workspaceId());
      if (this.alive) this.svc.say('Fetched.');
    } catch (e) {
      if (this.alive) this.svc.fail(errText(e));
    }
  }

  protected async doPush(): Promise<void> {
    if (this.svc.busy()) return;
    this.svc.dismiss();
    try {
      const r = await this.svc.push(this.workspaceId());
      if (!this.alive) return;
      this.svc.say(`Pushed ${r.pushed} ${r.pushed === 1 ? 'commit' : 'commits'} to ${r.upstream}.`);
      this.changed.emit();
    } catch (e) {
      if (this.alive) this.svc.fail(errText(e));
    }
  }
}
