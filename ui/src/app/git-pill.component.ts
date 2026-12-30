import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitCommitDto, type GitStatusDto } from './api.service';
import { pillAria, pillLabel, pushLabel } from './git-panel';
import { ago } from './notifications.service';
import { GitViewService } from './git/git-view.service';
import { MachineNameComponent } from './machine-name.component';

/** Refresh period while the pill is visible. */
export const GIT_POLL_MS = 30_000;
/** Grace before a hover-opened card closes, so the pointer can cross to it. */
const LEAVE_MS = 160;

/**
 * Title-bar git pill for the workspace's main checkout: branch, commits
 * ahead/behind its upstream, and a dot when there are uncommitted changes.
 * Hidden when the folder is not a git repo (or git is missing). Refreshes on
 * workspace change, window focus, every 30 s and when `refresh` changes;
 * one request in flight at a time.
 */
@Component({
  imports: [MachineNameComponent],
  selector: 'hmx-git-pill',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '[class.hidden]': '!status()',
    '(window:focus)': 'load()',
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'closeCard()',
    '(pointerenter)': 'onEnter()',
    '(pointerleave)': 'onLeave()',
  },
  template: `
    @if (status(); as s) {
      <button type="button" class="hmx-pill pill" [class.open]="card()" [class.active]="active()" aria-haspopup="dialog" [attr.aria-expanded]="card()" [attr.aria-label]="aria()" [title]="aria()" (click)="toggleCard()">
        <hmx-machine-name [workspaceId]="workspaceId()" />
        <span class="mark" aria-hidden="true">⎇</span>
        <span class="label"><span class="bn">{{ s.branch }}</span>@if (counts(); as c) {<span class="cn"> {{ c }}</span>}</span>
        @if (s.files.length) {
          <span class="dot" aria-hidden="true"></span>
        }
      </button>
      @if (card()) {
        <div class="hmx-pop card" role="dialog" aria-label="Git summary">
          <div class="row-head">
            <span class="title mono" [title]="s.branch">{{ s.branch }}</span>
            <span class="muted upstream" [title]="s.upstream ?? s.base ?? 'no upstream'">{{ s.upstream ?? s.base ?? 'no upstream' }}</span>
          </div>
          <div class="stats">
            <span>↑{{ s.ahead }} ahead</span>
            <span>↓{{ s.behind }} behind</span>
            <span>{{ s.files.length }} uncommitted</span>
          </div>
          @if (commits().length) {
            <ul class="commits">
              @for (c of commits(); track c.hash) {
                <li><span class="mono muted">{{ c.short }}</span> <span class="subj">{{ c.subject }}</span> <span class="muted">{{ when(c.timeSecs) }}</span></li>
              }
            </ul>
            @if (total() > commits().length) {
              <div class="hmx-pop-muted">and {{ total() - commits().length }} more</div>
            }
          }
          <div class="actions">
            <button type="button" class="act" (click)="go('view')">Open</button>
            @if (push().enabled) {
              <button type="button" class="act primary" (click)="go('push')">{{ push().text }}…</button>
            }
          </div>
        </div>
      }
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    .pill { gap: 6px; color: var(--text-2); max-width: 220px; }
    .mark { color: var(--text-3); }
    .pill.active { background: var(--selected); border-color: var(--field-border); }
    .label { display: flex; min-width: 0; color: var(--text); white-space: pre; font-variant-numeric: tabular-nums; }
    .bn { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .cn { flex: none; }
    /* Narrow title bar: the branch name gives way; ↑/↓ always stay. */
    @container chrome (max-width: 1100px) {
      .bn { max-width: 120px; }
    }
    .card { position: absolute; top: calc(100% - 6px); right: 0; width: 300px; box-sizing: border-box; padding: 12px 14px; display: flex; flex-direction: column; gap: 10px; }
    .row-head { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; }
    .title, .upstream { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .title { color: var(--text); font-weight: 500; flex: 0 1 auto; }
    .upstream { flex: 1 1 0; text-align: right; }
    .muted { color: var(--text-3); }
    .mono { font-family: var(--mono, ui-monospace, monospace); }
    /* Big ahead/behind counts wrap to a second line instead of spilling past the card edge. */
    .stats { display: flex; flex-wrap: wrap; gap: 2px 12px; color: var(--text-2); font-variant-numeric: tabular-nums; }
    .stats span { white-space: nowrap; }
    .commits { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 4px; }
    .commits li { display: flex; gap: 8px; align-items: baseline; min-width: 0; }
    .subj { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
    /* Open sits on its own row; Push takes its own full-width row below, so nothing overflows the card. */
    .actions { display: flex; flex-wrap: wrap; gap: 8px; padding-top: 10px; border-top: 1px solid var(--hairline); }
    .actions .act { flex: 1 1 0; min-width: 0; }
    .actions .act.primary { flex-basis: 100%; }
    .act { min-height: 26px; padding: 0 10px; border: 1px solid var(--field-border); border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; cursor: default; }
    .act:hover { background: var(--hover); color: var(--text); }
    .act.primary { background: var(--primary-bg); border-color: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
    .act:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-needs-you); }
  `,
})
export class GitPillComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Bump to force a refresh (after a commit or push). */
  readonly refresh = input(0);
  /** The Git view is showing (the pill stays lit). */
  readonly active = input(false);
  /** Open the Git view; `push` opens it with the push confirm showing. */
  readonly open = output<'view' | 'push'>();
  /** Whether the workspace is a git repo (drives the palette entry). */
  readonly repo = output<boolean>();

  private readonly api = inject(HmuxApi);
  private readonly gitView = inject(GitViewService);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly label = computed(() => (this.status() ? pillLabel(this.status()!) : ''));
  protected readonly counts = computed(() => {
    const st = this.status();
    return st ? [st.ahead ? `↑${st.ahead}` : '', st.behind ? `↓${st.behind}` : ''].filter(Boolean).join(' ') : '';
  });
  protected readonly aria = computed(() => (this.status() ? pillAria(this.status()!) : ''));
  protected readonly card = signal(false);
  protected readonly commits = signal<GitCommitDto[]>([]);
  protected readonly total = signal(0);
  protected readonly push = computed(() => (this.status() ? pushLabel(this.status()!) : { text: 'Push', enabled: false }));
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private pinned = false;
  private leaveTimer: ReturnType<typeof setTimeout> | null = null;
  private inflight = false;
  private again = false;
  private readonly timer = setInterval(() => this.load(), GIT_POLL_MS);

  constructor() {
    // A new workspace clears everything until its status loads. A refresh
    // (after a commit, switch, push…) keeps the current status: flipping the
    // repo flag off would close the Git view the action came from.
    let shownWs: string | null = null;
    effect(() => {
      const ws = this.workspaceId();
      this.refresh();
      untracked(() => {
        if (ws !== shownWs) {
          shownWs = ws;
          this.status.set(null);
          this.commits.set([]);
          this.total.set(0);
          this.repo.emit(false);
        }
        this.load();
      });
    });
  }

  protected toggleCard(): void {
    if (this.card() && this.pinned) return this.closeCard();
    this.pinned = true;
    this.showCard();
  }

  protected onEnter(): void {
    this.clearLeave();
    if (this.status() && !this.card()) this.showCard();
  }

  protected onLeave(): void {
    if (this.pinned) return;
    this.clearLeave();
    this.leaveTimer = setTimeout(() => this.card.set(false), LEAVE_MS);
  }

  private clearLeave(): void {
    if (this.leaveTimer) clearTimeout(this.leaveTimer);
    this.leaveTimer = null;
  }

  private showCard(): void {
    if (this.card()) return;
    this.card.set(true);
    // Cached commits (prefetched by load()) show instantly; refresh behind them.
    this.load();
    this.loadLog();
  }

  /** Fetch recent commits into the cache; stale results for another workspace are dropped. */
  private loadLog(): void {
    const ws = this.workspaceId();
    Promise.resolve()
      .then(() => this.api.gitLog(ws, 5))
      .then((l) => {
        if (ws === this.workspaceId()) {
          this.commits.set(l.commits);
          this.total.set(l.total);
        }
      })
      .catch(() => {});
  }

  protected closeCard(): void {
    this.pinned = false;
    this.clearLeave();
    this.card.set(false);
  }

  protected go(what: 'view' | 'push'): void {
    this.closeCard();
    this.open.emit(what);
  }

  protected onDocPointer(e: Event): void {
    if (this.card() && !this.host.nativeElement.contains(e.target as Node)) this.closeCard();
  }

  protected when(secs: number): string {
    const a = ago(secs * 1000, Date.now());
    return a === 'now' ? 'just now' : a + ' ago';
  }

  ngOnDestroy(): void {
    clearInterval(this.timer);
    this.clearLeave();
  }

  /** Fetch now; a call during a fetch schedules one more after it. */
  load(): void {
    if (this.inflight) {
      this.again = true;
      return;
    }
    this.inflight = true;
    const ws = this.workspaceId();
    Promise.resolve()
      .then(() => this.api.gitStatus(ws))
      .catch(() => null)
      .then((s) => {
        if (ws !== this.workspaceId()) return;
        this.gitView.putStatus(ws, s);
        // Keep the commit box's "Last: …" line warm too, so the Git pane opens complete.
        if (s && this.api.gitLastCommit) {
          this.api.gitLastCommit(ws).then(
            (l) => ws === this.workspaceId() && this.gitView.putLast(ws, l ?? null),
            () => {},
          );
        }
        this.status.set(s);
        this.repo.emit(!!s);
        if (s) this.loadLog();
      })
      .finally(() => {
        this.inflight = false;
        if (this.again) {
          this.again = false;
          this.load();
        }
      });
  }
}
