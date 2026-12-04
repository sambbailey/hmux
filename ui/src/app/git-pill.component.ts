import { ChangeDetectionStrategy, Component, OnDestroy, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitStatusDto } from './api.service';
import { pillAria, pillLabel } from './git-panel';

/** Refresh period while the pill is visible. */
export const GIT_POLL_MS = 30_000;

/**
 * Title-bar git pill for the workspace's main checkout: branch, commits
 * ahead/behind its upstream, and a dot when there are uncommitted changes.
 * Hidden when the folder is not a git repo (or git is missing). Refreshes on
 * workspace change, window focus, every 30 s and when `refresh` changes;
 * one request in flight at a time.
 */
@Component({
  selector: 'hmx-git-pill',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '[class.hidden]': '!status()',
    '(window:focus)': 'load()',
  },
  template: `
    @if (status(); as s) {
      <button type="button" class="hmx-pill pill" [attr.aria-label]="aria()" [title]="aria()" (click)="open.emit()">
        <span class="mark" aria-hidden="true">⎇</span>
        <span class="label">{{ label() }}</span>
        @if (s.files.length) {
          <span class="dot" aria-hidden="true"></span>
        }
      </button>
    }
  `,
  styles: `
    :host { display: flex; flex: none; align-items: center; height: 100%; }
    :host(.hidden) { display: none; }
    .pill { gap: 6px; color: var(--text-2); max-width: 220px; }
    .mark { color: var(--text-3); }
    .label { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-variant-numeric: tabular-nums; }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-needs-you); }
  `,
})
export class GitPillComponent implements OnDestroy {
  readonly workspaceId = input.required<string>();
  /** Bump to force a refresh (after a commit or push). */
  readonly refresh = input(0);
  readonly open = output<void>();
  /** Whether the workspace is a git repo (drives the palette entry). */
  readonly repo = output<boolean>();

  private readonly api = inject(HmuxApi);
  protected readonly status = signal<GitStatusDto | null>(null);
  protected readonly label = computed(() => (this.status() ? pillLabel(this.status()!) : ''));
  protected readonly aria = computed(() => (this.status() ? pillAria(this.status()!) : ''));
  private inflight = false;
  private again = false;
  private readonly timer = setInterval(() => this.load(), GIT_POLL_MS);

  constructor() {
    effect(() => {
      this.workspaceId();
      this.refresh();
      untracked(() => {
        this.status.set(null);
        this.repo.emit(false);
        this.load();
      });
    });
  }

  ngOnDestroy(): void {
    clearInterval(this.timer);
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
        this.status.set(s);
        this.repo.emit(!!s);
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
