import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, effect, inject, input, output, signal } from '@angular/core';
import { FileChangeDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { FileView, fileRows } from './file-rows';
import { FileDiffsComponent } from './file-diffs.component';
import { TicketCommitsComponent } from './ticket-commits.component';
import { TicketLayout, TicketNavComponent, TicketPosition, isTextField, quickKey } from './ticket-nav.component';
import { DRAWER_STYLES, checkSummary, errText, eventLine, isBusy } from './ticket-drawer.component';

const REVIEW_EVENTS = ['review_pass', 'review_send_back', 'review_gave_up', 'reviewer_failed', 'review_raised'];

/** What "Rebase first" sends back to the agent (the server requires notes). */
export const REBASE_NOTES = 'Rebase onto the base branch and resubmit.';

/**
 * Review panel for a ticket waiting on the owner: what changed (all, or since
 * the last review), the check result and the agent's summary, then Approve &
 * merge or Send back with notes.
 */
@Component({
  selector: 'hmx-review-drawer',
  imports: [TicketNavComponent, TicketCommitsComponent, FileDiffsComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', role: 'dialog', '[attr.aria-label]': '"Review T-" + ticket().id', '(keydown.escape)': 'onEscape($event)', '(keydown)': 'onKey($event)', '[attr.data-layout]': 'layout()' },
  template: `
    <header class="head">
      <span class="id mono">T-{{ ticket().id }} · Review</span>
      <hmx-ticket-nav [layout]="layout()" [position]="position()" closeLabel="Close review" (step)="step.emit($event)" (popOut)="popOut.emit(ticket().id)" (closed)="closed.emit()" />
    </header>
    <div class="hero">
      <h2 class="title">{{ ticket().title }}</h2>
    </div>
    <div class="cols">
    <div class="body main">
      @if (parent(); as p) {
        <div class="muted">Part of <button type="button" class="link mono" (click)="openTicket.emit(p.id)">T-{{ p.id }} {{ p.title }}</button></div>
      }
      @if (loadError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
      @if (ticket().lastError; as e) {
        <section>
          <h3 class="sec-title">Merge failed</h3>
          <div class="error merge-error" role="alert">{{ e }}</div>
        </section>
      }
      @if (ticket().subStatus === 'reviewing') {
        <section>
          <h3 class="sec-title">Reviewer</h3>
          <div class="muted reviewing">Reviewing…{{ (ticket().reviewRound ?? 0) > 0 ? ' round ' + ((ticket().reviewRound ?? 0) + 1) + '/' + ((ticket().reviewMaxRounds ?? 0) + 1) : '' }}. Approve and send back unlock when it finishes.</div>
        </section>
      }
      @if (verdicts(); as vs) {
        @if (vs.length) {
          <section>
            <h3 class="sec-title">Reviewer</h3>
            <ul class="verdicts">
              @for (v of vs; track v.id) {
                <li class="verdict">
                  <span class="vlabel">{{ v.line.label }}</span>
                  @if (v.line.detail) { <div class="vdetail">{{ v.line.detail }}</div> }
                </li>
              }
            </ul>
          </section>
        }
      }
      <section>
        <h3 class="sec-title">Agent summary</h3>
        @if (summary(); as s) {
          <div class="summary">{{ s }}</div>
        } @else {
          <div class="summary muted">No summary from the agent.</div>
        }
      </section>
      @if (check(); as c) {
        <section>
          <details class="check">
            <summary>{{ checkText(c) }} <span class="muted mono">{{ c.command }}</span></summary>
            <pre>{{ c.outputTail || '(no output)' }}</pre>
          </details>
        </section>
      }
      <section>
        <h3 class="sec-title">Send back</h3>
        <textarea class="notes" rows="2" placeholder="What should change?" aria-label="Notes for the agent" spellcheck="false"
          [value]="notes()" (input)="notes.set($any($event.target).value)"></textarea>
      </section>
      <section>
        <div class="changes-head">
          <h3 class="sec-title">Changes</h3>
          @if (commitCount(); as n) {
            <button type="button" class="commits-btn mono" [attr.aria-expanded]="showCommits()" (click)="showCommits.set(!showCommits())">
              <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M2.5 1.5L5.5 4 2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>
              {{ n }} {{ n === 1 ? 'commit' : 'commits' }}
            </button>
          }
          <span class="spacer"></span>
          <div class="seg" role="group" aria-label="Changes to show">
            <button type="button" class="btn" [class.on]="!since()" [attr.aria-pressed]="!since()" (click)="setSince(false)">All changes</button>
            <button type="button" class="btn" [class.on]="since()" [attr.aria-pressed]="since()" [disabled]="!hasReviewed()" (click)="setSince(true)">Since last review</button>
          </div>
        </div>
        @if (showCommits()) {
          <hmx-ticket-commits class="commit-list" [compact]="true" [workspaceId]="workspaceId()" [ticketId]="ticket().id" [branch]="ticket().branch" [version]="ticket().updatedMs" />
        }
        @if (files(); as fs) {
          @if (!fs.length && !loadError()) {
            <div class="muted">No changes.</div>
          }
          @if (fs.length) {
            <hmx-file-diffs [files]="fs" />
          }
        } @else {
          <div class="muted">Loading…</div>
        }
      </section>
      @if (actionError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
    </div>
    <aside class="rail" aria-label="Details">
      <div class="field"><span class="fk">Status</span><span class="fv">Review</span></div>
      @if (ticket().branch; as b) {
        <div class="field"><span class="fk">Branch</span><span class="fv mono" [title]="b">{{ b }}</span></div>
      }
      @if (ticket().diffStat; as d) {
        <div class="field"><span class="fk">Changes</span><span class="fv mono">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></span></div>
      }
      @if (check(); as c) {
        <div class="field"><span class="fk">Checks</span><span class="fv" [class.bad]="c.timedOut || c.exitCode !== 0">{{ c.timedOut ? 'Timed out' : c.exitCode === 0 ? 'Passed' : 'Failed' }}</span></div>
      }
    <footer class="foot rail-actions">
      @if (ticket().agentId) {
        <button type="button" class="btn" (click)="openTab.emit(ticket().agentId!)">Open tab</button>
      }
      @if (conflicts().length) {
        <span class="muted conflicts" [title]="conflicts().join('\n')">Conflicts with {{ ticket().baseBranch || 'the base branch' }}: {{ conflicts().join(', ') }}</span>
      } @else if (ticket().behindBase) {
        <span class="muted">Behind the base branch; merged in on approve.</span>
      }
      @if (confirmingDelete()) {
        <div class="hmx-confirm" role="group" aria-label="Confirm delete">
          <p class="q">Delete T-{{ ticket().id }}?</p>
          <p class="sub">Stops its agent and deletes its worktree and branch, including any commits.</p>
          <div class="row">
            <button type="button" class="btn" (click)="confirmingDelete.set(false)">Cancel</button>
            <button type="button" class="btn danger-fill" [disabled]="busy()" (click)="remove()">Delete</button>
          </div>
        </div>
      } @else {
        @if (conflicts().length) {
          <button type="button" class="btn primary" [disabled]="busy() || isBusy(ticket())" (click)="rebase()">Rebase first</button>
        } @else {
          <button type="button" class="btn primary" [disabled]="busy() || isBusy(ticket())" (click)="approve()">{{ ticket().parentId != null ? 'Approve' : 'Approve &amp; merge' }}</button>
        }
        <button type="button" class="btn" [disabled]="!notes().trim() || busy() || isBusy(ticket())" (click)="sendBack()">Send back</button>
        @if (!isBusy(ticket())) {
          <button type="button" class="btn danger" (click)="confirmingDelete.set(true)">Delete</button>
        }
      }
    </footer>
    </aside>
    </div>
    @if (layout() === 'modal') {
      <footer class="hints"><span class="kbd">Esc</span> close · <span class="kbd">← →</span> prev / next · <span class="kbd">⌘↵</span> open in tab</footer>
    }
  `,
  styles: `
    ${DRAWER_STYLES}
    :host { width: min(760px, 100%); }
    .link { padding: 0; border: 0; background: none; color: var(--text); font: inherit; text-decoration: underline; text-decoration-color: var(--divider); }
    .link:hover { text-decoration-color: currentColor; }
    .verdicts { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 8px; }
    .vlabel { color: var(--text); }
    .vdetail { color: var(--text-2); white-space: pre-wrap; overflow-wrap: anywhere; margin-top: 2px; }
    .reviewing { color: var(--st-running); }
    .summary { color: var(--text-2); white-space: pre-wrap; overflow-wrap: anywhere; }
    .changes-head { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
    .changes-head button { white-space: nowrap; }
    .changes-head .sec-title { margin: 0; }
    .commits-btn { display: flex; align-items: center; gap: 6px; min-height: 26px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .commits-btn:hover, .commits-btn[aria-expanded='true'] { background: var(--hover); color: var(--text-2); }
    .commits-btn .chev { transition: transform 120ms var(--ease); }
    .commits-btn[aria-expanded='true'] .chev { transform: rotate(90deg); }
    .commit-list { display: flex; margin: 0 0 14px; padding: 12px 14px; border-radius: 8px; background: var(--hover); }
    .seg { display: flex; gap: 4px; }
    .seg .btn { background: transparent; color: var(--text-3); }
    .seg .btn.on { background: var(--selected); color: var(--text); }
  `,
})
export class ReviewDrawerComponent {
  private readonly api = inject(HmuxApi);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly destroyRef = inject(DestroyRef);

  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();
  readonly closed = output<void>();
  /** Show this agent's tab (and close the board). */
  readonly openTab = output<string>();
  /** Select another ticket (a sub-task's epic). */
  readonly openTicket = output<number>();
  /** Quick look on the board, or the full-height ticket tab. */
  readonly layout = input<TicketLayout>('modal');
  /** This ticket's place in the board's order (quick look only). */
  readonly position = input<TicketPosition | null>(null);
  /** Step to the previous or next ticket on the board. */
  readonly step = output<-1 | 1>();
  /** Open this ticket in its own tab. */
  readonly popOut = output<number>();
  /** A sub-task's epic. */
  readonly parent = input<TicketDto | null>(null);

  protected readonly detail = signal<TicketDetailDto | null>(null);
  /** Commits on the branch; the list itself opens under Changes on demand. */
  protected readonly commitCount = signal(0);
  protected readonly showCommits = signal(false);
  protected readonly files = signal<FileView[] | null>(null);
  protected readonly since = signal(false);
  protected readonly notes = signal('');
  protected readonly busy = signal(false);
  protected readonly confirmingDelete = signal(false);
  protected readonly isBusy = isBusy;
  protected readonly loadError = signal('');
  protected readonly actionError = signal('');
  protected readonly checkText = checkSummary;
  protected readonly conflicts = computed(() => this.ticket().baseConflicts ?? []);
  protected readonly check = computed(() => this.detail()?.checks.at(-1) ?? null);
  protected readonly hasReviewed = computed(() => !!this.detail()?.run?.reviewedSha);
  protected readonly summary = computed(() => {
    const e = [...(this.detail()?.events ?? [])].reverse().find((x) => x.kind === 'submit');
    const s = (e?.payload as { summary?: unknown } | undefined)?.summary;
    return typeof s === 'string' ? s : '';
  });
  /** What the reviewer did on this run, oldest first: verdicts, send-backs, raised tickets. */
  protected readonly verdicts = computed(() =>
    (this.detail()?.events ?? [])
      .filter((e) => REVIEW_EVENTS.includes(e.kind))
      .map((e) => ({ id: e.id, line: eventLine(e) })),
  );
  private seq = 0;
  private alive = true;

  constructor() {
    afterNextRender(() => this.host.nativeElement.focus());
    this.destroyRef.onDestroy(() => (this.alive = false));
    // Reload when the board row changes or the all/since toggle flips.
    effect(() => {
      const t = this.ticket();
      void this.load(t, this.since());
    });
  }

  protected setSince(v: boolean): void {
    this.since.set(v);
  }

  private async load(t: TicketDto, since: boolean): Promise<void> {
    const seq = ++this.seq;
    try {
      const [d, changes] = await Promise.all([
        this.api.ticketDetail(this.workspaceId(), t.id),
        this.api.ticketChanges(this.workspaceId(), t.id, since),
      ]);
      if (!this.alive || seq !== this.seq) return;
      this.detail.set(d);
      void this.api.ticketCommits(this.workspaceId(), t.id).then(
        (c) => this.alive && seq === this.seq && this.commitCount.set(c.commits.length),
        () => {},
      );
      this.files.set(changes.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) })));
      this.loadError.set('');
    } catch (e) {
      if (this.alive && seq === this.seq) {
        this.loadError.set(errText(e));
        this.files.update((f) => f ?? []);
      }
    }
  }

  protected onKey(e: KeyboardEvent): void {
    const k = quickKey(e, this.layout());
    if (k === null) return;
    e.preventDefault();
    if (k === 'pop') this.popOut.emit(this.ticket().id);
    else this.step.emit(k);
  }

  protected onEscape(e: Event): void {
    e.stopPropagation();
    // Esc in a text field only leaves the field: a second Esc closes.
    const t = e.target as HTMLElement | null;
    if (t && t !== this.host.nativeElement && isTextField(t)) {
      t.blur();
      this.host.nativeElement.focus();
      return;
    }
    this.closed.emit();
  }

  protected approve(): Promise<void> {
    return this.act(() => this.api.ticketApprove(this.workspaceId(), this.ticket().id));
  }

  protected rebase(): Promise<void> {
    return this.act(() => this.api.ticketSendBack(this.workspaceId(), this.ticket().id, REBASE_NOTES));
  }

  protected sendBack(): Promise<void> {
    const notes = this.notes().trim();
    if (!notes) return Promise.resolve();
    return this.act(() => this.api.ticketSendBack(this.workspaceId(), this.ticket().id, notes));
  }

  protected remove(): Promise<void> {
    return this.act(() => this.api.ticketDelete(this.workspaceId(), this.ticket().id));
  }

  /** Run an action; success closes the drawer, a refusal shows its reason inline. */
  private async act(f: () => Promise<unknown>): Promise<void> {
    this.busy.set(true);
    this.actionError.set('');
    try {
      await f();
      this.closed.emit();
    } catch (e) {
      this.actionError.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}
