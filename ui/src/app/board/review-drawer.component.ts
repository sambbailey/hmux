import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, effect, inject, input, output, signal } from '@angular/core';
import { FileChangeDto, HmuxApi, TicketDetailDto, TicketDto } from '../api.service';
import { FileView, fileRows } from './file-rows';
import { FileDiffsComponent } from './file-diffs.component';
import { TicketCommitsComponent } from './ticket-commits.component';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { isTextField } from './ticket-nav.component';
import { TicketBarComponent } from './ticket-bar.component';
import { MergeResultComponent } from './merge-result.component';
import { ProofSectionComponent } from './proof-section.component';
import { CopyReportComponent } from './copy-report.component';
import { DRAWER_STYLES, checkSummary, errText, eventLine, isBusy } from './ticket-drawer.component';
import { SENT_BACK_LINE, ticketLabel, waitsForSlot } from './ticket-card.component';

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
  imports: [CopyReportComponent, MergeResultComponent, ProofSectionComponent, TicketBarComponent, TicketCommitsComponent, FileDiffsComponent, ConfirmDialogComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', role: 'dialog', '[attr.aria-label]': '"Review " + label()', '(keydown.escape)': 'onEscape($event)', '[attr.data-layout]': '"page"' },
  template: `
    <hmx-ticket-bar [label]="label()" [title]="ticket().title" state="Review" dot="done" (closed)="closed.emit()">
      <hmx-copy-report barMore data-keep-open [workspaceId]="workspaceId()" [ticketId]="ticket().id" />
      @if (ticket().agentId) {
        <button barMore type="button" class="hmx-gbtn" (click)="openTab.emit(ticket().agentId!)">Open tab</button>
      }
      @if (!isBusy(ticket())) {
        <button barMore type="button" class="hmx-gbtn bar-danger" (click)="confirmingDelete.set(true)">Delete</button>
      }
      @if (!waiting()) {
        <button type="button" class="hmx-gbtn" [disabled]="!notes().trim() || busy() || isBusy(ticket())" (click)="sendBack()">Send back</button>
      }
      @if (waiting()) {
        <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="startNow()">Start now</button>
      } @else if (conflicts().length) {
        <button type="button" class="hmx-gbtn primary" [disabled]="busy() || isBusy(ticket())" (click)="rebase()">Rebase first</button>
      } @else {
        <button type="button" class="hmx-gbtn primary" [disabled]="busy() || isBusy(ticket())" (click)="approve()">{{ ticket().subStatus === 'proving' ? 'Approve without proof' : ticket().parentId != null ? 'Approve' : 'Approve &amp; merge' }}</button>
      }
    </hmx-ticket-bar>
    <div class="page">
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
      <hmx-merge-result [workspaceId]="workspaceId()" [ticketId]="ticket().id" [version]="ticket().updatedMs" />
      @if (waiting()) {
        <div class="muted waiting">{{ sentBackLine }}</div>
      }
      @if (ticket().subStatus === 'reviewing') {
        <section>
          <h3 class="sec-title">Reviewer</h3>
          <div class="muted reviewing">Reviewing…{{ (ticket().reviewRound ?? 0) > 0 ? ' round ' + ((ticket().reviewRound ?? 0) + 1) + '/' + ((ticket().reviewMaxRounds ?? 0) + 1) : '' }}. Approve and send back unlock when it finishes.</div>
        </section>
      }
      @if (ticket().subStatus === 'checking and reviewing') {
        <section>
          <h3 class="sec-title">Reviewer</h3>
          <div class="muted reviewing">Reviewing while the checks run. Approve and send back unlock when both finish.</div>
        </section>
      }
      @if (ticket().state === 'review' && ticket().subStatus === 'running checks') {
        <section>
          <h3 class="sec-title">Reviewer</h3>
          <div class="muted reviewing">Review passed. Approve and send back unlock when the checks finish.</div>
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
      <hmx-proof-section [workspaceId]="workspaceId()" [ticketId]="ticket().id" [version]="ticket().updatedMs" (openTicket)="openTicket.emit($event)" />
      <section>
        <h3 class="sec-title">Agent summary</h3>
        @if (summary(); as s) {
          <div class="summary">{{ s }}</div>
        } @else if (detail()) {
          <div class="summary muted">No summary from the agent.</div>
        } @else if (!detailError()) {
          <div class="summary muted">Loading…</div>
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
      @if (!waiting()) {
        <section>
          <h3 class="sec-title">Send back</h3>
          <textarea class="notes" rows="2" placeholder="What should change?" aria-label="Notes for the agent" spellcheck="false"
            [value]="notes()" (input)="notes.set($any($event.target).value)"></textarea>
        </section>
      }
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
          @if (!fs.length && !changesError()) {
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
      <h2 class="rtitle">{{ ticket().title }}</h2>
      <div class="field"><span class="fk">Status</span><span class="fv">Review</span></div>
      @if (ticket().branch; as b) {
        <div class="field"><span class="fk">Branch</span><span class="fv mono" [title]="b">{{ b }}</span></div>
      }
      @if (diffStat(); as d) {
        <div class="field"><span class="fk">Changes</span><span class="fv mono">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></span></div>
      }
      @if (check(); as c) {
        <div class="field"><span class="fk">Checks</span><span class="fv" [class.bad]="c.timedOut || c.exitCode !== 0">{{ c.timedOut ? 'Timed out' : c.exitCode === 0 ? 'Passed' : 'Failed' }}</span></div>
      }
      @if (conflicts().length) {
        <div class="muted conflicts" [title]="conflicts().join('\n')">Conflicts with {{ ticket().baseBranch || 'the base branch' }}: {{ conflicts().join(', ') }}</div>
      } @else if (ticket().behindBase) {
        <div class="muted">Behind the base branch; merged in on approve.</div>
      }
    </aside>
    </div>
    </div>
    @if (confirmingDelete()) {
      <hmx-confirm-dialog [title]="'Delete T-' + ticket().id + '?'" body="Stops its agent and deletes its worktree and branch, including any commits."
        confirmLabel="Delete" [danger]="true" (confirmed)="confirmingDelete.set(false); remove()" (cancelled)="confirmingDelete.set(false)" />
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
    .changes-head { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 8px; }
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
  protected readonly label = computed(() => ticketLabel(this.ticket()));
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
  /** A sub-task's epic. */
  readonly parent = input<TicketDto | null>(null);

  protected readonly detail = signal<TicketDetailDto | null>(null);
  /** Fresh from the details; the board's is the last one stored, and only for Review. */
  protected readonly diffStat = computed(() => {
    const d = this.detail()?.ticket;
    return (d?.id === this.ticket().id ? d.diffStat : null) ?? this.ticket().diffStat;
  });
  /** Commits on the branch; the list itself opens under Changes on demand. */
  protected readonly commitCount = signal(0);
  protected readonly showCommits = signal(false);
  protected readonly files = signal<FileView[] | null>(null);
  protected readonly since = signal(false);
  protected readonly notes = signal('');
  protected readonly busy = signal(false);
  protected readonly confirmingDelete = signal(false);
  protected readonly isBusy = isBusy;
  protected readonly sentBackLine = SENT_BACK_LINE;
  protected readonly waiting = computed(() => waitsForSlot(this.ticket()));
  protected readonly detailError = signal('');
  protected readonly changesError = signal('');
  protected readonly loadError = computed(() => this.detailError() || this.changesError());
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

  /** The details and the diff load side by side: a big diff must not hold back the summary. */
  private async load(t: TicketDto, since: boolean): Promise<void> {
    const seq = ++this.seq;
    const current = () => this.alive && seq === this.seq;
    await Promise.all([this.loadDetail(t, current), this.loadChanges(t, since, current)]);
  }

  private async loadDetail(t: TicketDto, current: () => boolean): Promise<void> {
    try {
      const d = await this.api.ticketDetail(this.workspaceId(), t.id);
      if (!current()) return;
      this.detail.set(d);
      this.detailError.set('');
      void this.api.ticketCommits(this.workspaceId(), t.id).then(
        (c) => current() && this.commitCount.set(c.commits.length),
        () => {},
      );
    } catch (e) {
      if (current()) this.detailError.set(errText(e));
    }
  }

  private async loadChanges(t: TicketDto, since: boolean, current: () => boolean): Promise<void> {
    try {
      const changes = await this.api.ticketChanges(this.workspaceId(), t.id, since);
      if (!current()) return;
      this.files.set(changes.map((f) => ({ path: f.path, status: f.status, rows: fileRows(f) })));
      this.changesError.set('');
    } catch (e) {
      if (!current()) return;
      this.changesError.set(errText(e));
      this.files.update((f) => f ?? []);
    }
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

  /** Go on now, over the running limit. */
  protected startNow(): Promise<void> {
    return this.act(() => this.api.ticketStart(this.workspaceId(), this.ticket().id));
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
