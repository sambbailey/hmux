import { ChangeDetectionStrategy, Component, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { HmuxApi, type GitLogDto, type GitStatusDto, type GraphDto } from '../api.service';
import { pushConfirmText, pushLabel } from '../git-panel';
import { ago } from '../notifications.service';
import { GitMoreComponent } from './git-more.component';
import { GitSwitcherComponent } from './git-switcher.component';
import { GitViewService } from './git-view.service';
import { MachineNameComponent } from '../machine-name.component';

/** Subjects listed under the push confirmation. */
const CONFIRM_SUBJECTS = 5;
const LOG_LIMIT = 200;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The Git screen's top bar: branch, ↑ahead ↓behind, upstream, when it last
 * fetched, Fetch, Pull (only when behind) and Push / Publish behind a confirm
 * card listing what goes out. Esc cancels the confirm. In a narrow bar Undo,
 * Redo and Branch are behind ⋯.
 */
@Component({
  selector: 'hmx-git-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MachineNameComponent, GitMoreComponent, GitSwitcherComponent],
  host: { '(keydown.escape)': 'onEscape($event)' },
  template: `
    <div class="bar">
      <hmx-machine-name [workspaceId]="workspaceId()" />
      @if (status(); as s) {
        <span class="bwrap">
          <button type="button" class="bname" [title]="s.branch + ' · switch branch'" aria-haspopup="dialog" [attr.aria-expanded]="switching()" (click)="switching.set(!switching())">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="4.5" cy="3.5" r="1.6"/><circle cx="4.5" cy="12.5" r="1.6"/><circle cx="11.5" cy="5.5" r="1.6"/><path d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.4-7 3.4"/></svg>
            <span class="bn">{{ s.branch }}</span>
            <svg class="car" width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 3.5l3 3 3-3"/></svg>
          </button>
          @if (switching()) {
            <hmx-git-switcher [workspaceId]="workspaceId()" [branches]="graph()?.branches ?? []" (closed)="switching.set(false)" (switched)="changed.emit()" />
          }
        </span>
        @if (s.ahead || s.behind) {
          <span class="counts mono">{{ counts() }}</span>
        }
        <span class="up">· {{ s.upstream ? s.upstream : s.base ? 'no upstream · compared with ' + s.base : 'no upstream' }}</span>
      }
      <span class="sp"></span>
      @if (status(); as s) {
        <span class="wide">
          <button type="button" class="hmx-gbtn" [disabled]="!undoable() || !!svc.busy()" [title]="undoTitle()" (click)="doUndo()">↶ Undo</button>
          <button type="button" class="hmx-gbtn" [disabled]="!svc.undone() || !!svc.busy()" [title]="redoTitle()" (click)="doRedo()">↷ Redo</button>
          <span class="hr"></span>
          <button type="button" class="hmx-gbtn" [disabled]="!!svc.busy()" title="New branch from HEAD" (click)="svc.askNewBranch(null, $any($event.currentTarget))">Branch</button>
          <span class="hr"></span>
        </span>
        <hmx-git-more [canUndo]="undoable() && !svc.busy()" [undoTitle]="undoTitle()" [canRedo]="!!svc.undone() && !svc.busy()" [redoTitle]="redoTitle()" [busy]="!!svc.busy()" (undo)="doUndo()" (redo)="doRedo()" (branch)="svc.askNewBranch(null, $event)" />
        <button type="button" class="hmx-gbtn" [disabled]="svc.fetching() || !!svc.busy()" aria-label="Fetch" [title]="fetchedText() || 'Fetch'" (click)="doFetch()">
          <svg class="fi" [class.spin]="svc.fetching()" width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 2.5v3h-3"/></svg><span class="fl"> Fetch</span>
        </button>
        @if (s.upstream && s.behind) {
          <button type="button" class="hmx-gbtn" [disabled]="!!svc.busy()" (click)="doPull()">Pull ↓{{ s.behind }}</button>
        }
        <button type="button" class="hmx-gbtn primary" [disabled]="!push().enabled || !!svc.busy()" [title]="push().enabled ? '' : 'Nothing to push'" (click)="askPush()">{{ push().text }}</button>
      }
      <button type="button" class="x" aria-label="Close Git" title="Close (Esc)" (click)="closed.emit()">
        <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M3 3l6 6M9 3l-6 6"/></svg>
      </button>
      @if (svc.busy() || svc.fetching()) {
        <div class="busy" role="progressbar" aria-label="Working"></div>
      }
    </div>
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
          <button type="button" class="hmx-gbtn" (click)="confirming.set(false)">Cancel</button>
          <button type="button" class="hmx-gbtn primary go" (click)="doPush()">{{ s.upstream ? 'Push' : 'Publish' }}</button>
        </div>
      </div>
    }
  `,
  styles: `
    :host { flex: none; display: flex; flex-direction: column; grid-column: 1 / -1; border-bottom: 1px solid var(--hairline); }
    .bar { container: gitbar / inline-size; position: relative; z-index: 20; display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 12px 0 16px; }
    .bwrap { position: relative; display: inline-flex; min-width: 0; }
    .bname { display: inline-flex; align-items: center; gap: 6px; min-width: 0; max-width: 320px; height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); font-weight: 600; }
    .bname:hover, .bname[aria-expanded='true'] { background: var(--hover-strong); }
    .bname svg { flex: none; }
    .car { color: var(--text-3); }
    .bn { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .counts { flex: none; white-space: nowrap; color: var(--text-2); }
    .wide { display: contents; }
    hmx-git-more { display: none; flex: none; }
    .up { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .sp { flex: 1; }
    .hr { flex: none; width: 1px; height: 16px; background: var(--hairline); }
    .fi { vertical-align: -1px; }
    .fi.spin { animation: spin 1s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    .busy { position: absolute; left: 0; right: 0; bottom: -1px; height: 2px; overflow: hidden; }
    .busy::after { content: ''; position: absolute; inset: 0 auto 0 0; width: 30%; background: linear-gradient(90deg, transparent, var(--text-3), transparent); animation: slide 1.1s ease-in-out infinite; }
    @keyframes slide { from { transform: translateX(-100%); } to { transform: translateX(340%); } }
    @media (prefers-reduced-motion: reduce) { .busy::after { width: 100%; animation: none; opacity: 0.5; } .fi.spin { animation: none; } }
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
    .x { flex: none; display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .x:hover { background: var(--hover-strong); color: var(--text); }
    :is(button):focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .mono { font-family: var(--font-mono); }
    /* The whole row needs about 640px. */
    @container gitbar (max-width: 640px) {
      .wide, .up { display: none; }
      hmx-git-more { display: inline-flex; }
    }
    @container gitbar (max-width: 520px) { .fl { display: none; } }
  `,
})
export class GitBarComponent {
  readonly workspaceId = input.required<string>();
  readonly status = input<GitStatusDto | null>(null);
  /** The graph's branches feed the switcher. */
  readonly graph = input<GraphDto | null>(null);
  /** Open the push confirm as soon as the status is in (the pill's Push). */
  readonly autoPush = input(false);
  readonly closed = output<void>();
  /** A fetch, pull or push changed git state. */
  readonly changed = output<void>();

  protected readonly svc = inject(GitViewService);
  private readonly api = inject(HmuxApi);

  protected readonly log = signal<GitLogDto>({ commits: [], total: 0 });
  protected readonly confirming = signal(false);
  protected readonly switching = signal(false);
  private readonly now = signal(Date.now());

  protected readonly counts = computed(() => {
    const s = this.status();
    return s ? [s.ahead ? `↑${s.ahead}` : '', s.behind ? `↓${s.behind}` : ''].filter(Boolean).join(' ') : '';
  });
  protected readonly push = computed(() => {
    const s = this.status();
    return s ? pushLabel(s) : { text: 'Push', enabled: false };
  });
  protected readonly undoable = computed(() => !!this.svc.lastCommit()?.undoable);
  protected readonly undoTitle = computed(() => {
    const l = this.svc.lastCommit();
    if (!l) return 'No commit yet';
    if (l.undoable) return `Take ${l.short} back; its changes stay in your files`;
    return l.pushed ? 'Already pushed' : l.merge ? 'The last commit is a merge' : 'This commit can’t be undone';
  });
  protected readonly redoTitle = computed(() => {
    const u = this.svc.undone();
    return u ? `Take ${u.short} again` : 'Nothing to redo';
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
    // The last commit, for Undo: now, and after each fetch, pull, push, switch or commit.
    effect(() => {
      const ws = this.workspaceId();
      this.svc.tick();
      untracked(() => void this.svc.refreshLast(ws));
    });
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

  protected async doUndo(): Promise<void> {
    if (!(await this.svc.undoLast(this.workspaceId()))) return;
    this.svc.tick.update((x) => x + 1);
    this.changed.emit();
  }

  protected async doRedo(): Promise<void> {
    await this.svc.redo(this.workspaceId());
    this.changed.emit();
  }

  protected async doFetch(): Promise<void> {
    this.svc.clearErr();
    try {
      await this.svc.fetch(this.workspaceId());
    } catch (e) {
      this.svc.fail(errText(e));
    }
  }

  protected async doPull(): Promise<void> {
    if (this.svc.busy()) return;
    this.svc.clearErr();
    this.svc.busy.set('pull');
    try {
      const n = await this.api.gitPull(this.workspaceId());
      this.svc.say(n ? `Pulled ${n} ${n === 1 ? 'commit' : 'commits'}.` : 'Already up to date.');
      this.changed.emit();
      this.svc.tick.update((x) => x + 1);
    } catch (e) {
      this.svc.fail(errText(e));
    } finally {
      this.svc.busy.set(null);
    }
  }

  /** Read what would go out, then show the confirm card. */
  protected async askPush(): Promise<void> {
    if (!this.push().enabled || this.svc.busy()) return;
    this.svc.clearErr();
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
    this.svc.clearErr();
    try {
      const r = await this.svc.push(this.workspaceId());
      this.svc.say(`Pushed ${r.pushed} ${r.pushed === 1 ? 'commit' : 'commits'} to ${r.upstream}.`);
      this.changed.emit();
    } catch (e) {
      this.svc.fail(errText(e));
    }
  }

  protected onEscape(e: Event): void {
    if (this.switching()) {
      this.switching.set(false);
    } else if (!this.confirming()) return;
    e.preventDefault();
    e.stopPropagation();
    this.confirming.set(false);
  }
}
