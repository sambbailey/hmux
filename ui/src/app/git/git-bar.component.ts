import { ChangeDetectionStrategy, Component, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitLogDto, type GitStatusDto } from '../api.service';
import { pushConfirmText, pushLabel } from '../git-panel';
import { ago } from '../notifications.service';
import { GitViewService } from './git-view.service';

/** Subjects listed under the push confirmation. */
const CONFIRM_SUBJECTS = 5;
const LOG_LIMIT = 200;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The Git screen's top bar: branch, ↑ahead ↓behind, upstream, when it last
 * fetched, Fetch, Pull (only when behind) and Push / Publish behind a confirm
 * card listing what goes out. Esc cancels the confirm.
 */
@Component({
  selector: 'hmx-git-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(keydown.escape)': 'onEscape($event)' },
  template: `
    <div class="bar">
      @if (status(); as s) {
        <span class="bname" [title]="s.branch">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
          <span class="bn">{{ s.branch }}</span>
        </span>
        @if (s.ahead || s.behind) {
          <span class="counts mono">{{ counts() }}</span>
        }
        <span class="up">· {{ s.upstream ? s.upstream : s.base ? 'no upstream · compared with ' + s.base : 'no upstream' }}</span>
      }
      <span class="sp"></span>
      @if (status(); as s) {
        @if (fetchedText(); as ft) {
          <span class="meta">{{ ft }}</span>
        }
        <button type="button" class="gbtn" [disabled]="svc.fetching() || !!svc.busy()" (click)="doFetch()">{{ svc.fetching() ? 'Fetching…' : 'Fetch' }}</button>
        @if (s.upstream && s.behind) {
          <button type="button" class="gbtn" [disabled]="!!svc.busy()" (click)="doPull()">{{ svc.busy() === 'pull' ? 'Pulling…' : 'Pull ↓' + s.behind }}</button>
        }
        <button type="button" class="gbtn primary" [disabled]="!push().enabled || !!svc.busy()" (click)="askPush()">
          {{ svc.busy() === 'push' ? 'Pushing…' : push().text }}
        </button>
      }
      <button type="button" class="x" aria-label="Close Git" title="Close (Esc)" (click)="closed.emit()">
        <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M3 3l6 6M9 3l-6 6"/></svg>
      </button>
    </div>
    @if (notice(); as n) {
      <div class="line ok" role="status">{{ n }}</div>
    }
    @if (error(); as e) {
      <div class="line err" role="alert">{{ e }}</div>
    }
    @if (confirming() && status(); as s) {
      <div class="shade" (click)="confirming.set(false)"></div>
      <div class="confirm hmx-pop" role="alertdialog" aria-labelledby="git-confirm-text">
        <h4 id="git-confirm-text">{{ confirmText() }}</h4>
        <p>Anyone using this branch will see them.</p>
        @if (log().commits.length) {
          <ul>
            @for (c of confirmCommits(); track c.hash) {
              <li><span class="mono">{{ c.short }}</span><span class="cs">{{ c.subject }}</span></li>
            }
            @if (log().total > confirmCommits().length) {
              <li class="more">and {{ log().total - confirmCommits().length }} more</li>
            }
          </ul>
        }
        <div class="row">
          <button type="button" class="gbtn" (click)="confirming.set(false)">Cancel</button>
          <button type="button" class="gbtn primary go" (click)="doPush()">{{ s.upstream ? 'Push' : 'Publish' }}</button>
        </div>
      </div>
    }
  `,
  styles: `
    :host { flex: none; display: flex; flex-direction: column; grid-column: 1 / -1; border-bottom: 1px solid var(--hairline); }
    .bar { display: flex; align-items: center; gap: 10px; height: 44px; padding: 0 12px 0 16px; }
    .bname { display: inline-flex; align-items: center; gap: 6px; min-width: 0; max-width: 320px; color: var(--text); font-weight: 600; }
    .bn { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .counts { color: var(--text-2); }
    .up { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .sp { flex: 1; }
    .meta { color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); white-space: nowrap; }
    .line { padding: 6px 16px; border-top: 1px solid var(--hairline); font-size: calc(12px * var(--text-scale, 1)); white-space: pre-wrap; overflow-wrap: anywhere; }
    .ok { color: var(--st-done); }
    .err { color: var(--danger); max-height: 120px; overflow: auto; }
    .shade { position: absolute; inset: 44px 0 0; z-index: 30; background: color-mix(in srgb, var(--shade) 25%, transparent); }
    .confirm { position: absolute; top: 48px; right: 14px; z-index: 31; width: 360px; box-sizing: border-box; padding: 14px; }
    h4 { margin: 0 0 4px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    p { margin: 0 0 8px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    ul { margin: 0 0 12px; padding: 0; list-style: none; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    li { display: flex; gap: 8px; line-height: 22px; min-width: 0; }
    li .mono { flex: none; color: var(--text-3); }
    .cs { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .more { color: var(--text-3); }
    .row { display: flex; justify-content: flex-end; gap: 8px; }
    button { font: inherit; cursor: default; }
    .gbtn { height: 28px; padding: 0 12px; border: 1px solid var(--border); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; }
    .gbtn:hover:not(:disabled) { background: var(--button-hover); color: var(--text); }
    .gbtn:disabled { opacity: 0.4; }
    .gbtn.primary { background: var(--primary-bg); border-color: transparent; color: var(--primary-fg); font-weight: 500; }
    .gbtn.primary:hover:not(:disabled) { background: var(--primary-hover); color: var(--primary-fg); }
    .x { display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    :is(button):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--font-mono); }
  `,
})
export class GitBarComponent {
  readonly workspaceId = input.required<string>();
  readonly status = input<GitStatusDto | null>(null);
  /** Open the push confirm as soon as the status is in (the pill's Push). */
  readonly autoPush = input(false);
  readonly closed = output<void>();
  /** A fetch, pull or push changed git state. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);

  protected readonly log = signal<GitLogDto>({ commits: [], total: 0 });
  protected readonly confirming = signal(false);
  protected readonly error = signal('');
  protected readonly notice = signal('');
  private readonly now = signal(Date.now());

  protected readonly counts = computed(() => {
    const s = this.status();
    return s ? [s.ahead ? `↑${s.ahead}` : '', s.behind ? `↓${s.behind}` : ''].filter(Boolean).join(' ') : '';
  });
  protected readonly push = computed(() => {
    const s = this.status();
    return s ? pushLabel(s) : { text: 'Push', enabled: false };
  });
  protected readonly confirmCommits = computed(() => this.log().commits.slice(0, CONFIRM_SUBJECTS));
  protected readonly confirmText = computed(() => {
    const s = this.status();
    return s ? pushConfirmText(s, this.log().commits) : '';
  });
  protected readonly fetchedText = computed(() => {
    const at = this.svc.fetchedAt()[this.workspaceId()];
    if (!at) return '';
    const s = ago(at, this.now());
    return s === 'now' ? 'fetched just now' : `fetched ${s} ago`;
  });

  private autoPushed = false;

  constructor() {
    effect(() => {
      const s = this.status();
      this.svc.fetchedAt();
      untracked(() => {
        this.now.set(Date.now());
        if (s && this.autoPush() && !this.autoPushed) {
          this.autoPushed = true;
          void this.askPush();
        }
      });
    });
  }

  protected async doFetch(): Promise<void> {
    this.error.set('');
    try {
      await this.svc.fetch(this.workspaceId());
    } catch (e) {
      this.error.set(errText(e));
    }
  }

  protected async doPull(): Promise<void> {
    if (this.svc.busy()) return;
    this.error.set('');
    this.notice.set('');
    this.svc.busy.set('pull');
    try {
      const n = await this.api.gitPull(this.workspaceId());
      this.notice.set(n ? `Pulled ${n} ${n === 1 ? 'commit' : 'commits'}.` : 'Already up to date.');
      this.changed.emit();
      this.svc.tick.update((x) => x + 1);
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.svc.busy.set(null);
    }
  }

  /** Read what would go out, then show the confirm card. */
  protected async askPush(): Promise<void> {
    if (!this.push().enabled || this.svc.busy()) return;
    this.error.set('');
    this.notice.set('');
    const ws = this.workspaceId();
    try {
      const l = await this.api.gitLog(ws, LOG_LIMIT);
      if (ws === this.workspaceId()) this.log.set(l);
    } catch {
      this.log.set({ commits: [], total: 0 });
    }
    this.confirming.set(true);
    queueMicrotask(() => document.querySelector<HTMLButtonElement>('hmx-git-bar .confirm .go')?.focus());
  }

  protected async doPush(): Promise<void> {
    if (this.svc.busy()) return;
    this.confirming.set(false);
    this.error.set('');
    try {
      const r = await this.svc.push(this.workspaceId());
      this.notice.set(`Pushed ${r.pushed} ${r.pushed === 1 ? 'commit' : 'commits'} to ${r.upstream}.`);
      this.changed.emit();
    } catch (e) {
      this.error.set(errText(e));
    }
  }

  protected onEscape(e: Event): void {
    if (!this.confirming()) return;
    e.preventDefault();
    e.stopPropagation();
    this.confirming.set(false);
  }
}
