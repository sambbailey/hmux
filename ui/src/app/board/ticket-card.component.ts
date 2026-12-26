import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { TicketDto } from '../api.service';
import { formatDuration, formatElapsed } from '../elapsed';
import { formatWhen } from '../usage';
import { ClaudeMarkComponent } from '../claude-mark.component';

/** The status dot colour a ticket state maps to (the tokens `status.ts` names). */
export function ticketDot(t: Pick<TicketDto, 'state'> & { subStatus?: string | null }): string {
  switch (t.state) {
    case 'in_progress': return 'running';
    case 'blocked': return 'needs_you';
    // A sub-task waiting on its lead (ready to merge, or mid-conflict) is not done.
    case 'review': return t.subStatus === 'ready to merge' || t.subStatus === 'conflict' || t.subStatus === 'waiting for main checkout' ? 'idle' : 'done';
    case 'done': return 'done';
    default: return 'idle';
  }
}

/** `T-90` for a ticket, `T-90.1` for the first sub-task of epic 90. */
export function ticketLabel(t: Pick<TicketDto, 'id' | 'parentId' | 'subtaskIndex'>): string {
  return t.parentId != null && t.subtaskIndex != null ? `T-${t.parentId}.${t.subtaskIndex}` : `T-${t.id}`;
}

/**
 * One ticket on the board, three lines at most: id with one fact on the right
 * (timer, diff stat, completed-in or wait), the title, and one status line.
 * Colour only marks what needs attention.
 */
@Component({
  selector: 'hmx-ticket-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent],
  host: { '[class.blocked]': 'ticket().state === "blocked"', '[class.planning]': 'planning()' },
  template: `
    <div class="top mono">
      @if (dot() === 'running' || dot() === 'needs_you' || dot() === 'limited') {
        <span class="dot" [attr.data-status]="dot()" aria-hidden="true"></span>
      }
      @if (planning()) { <hmx-claude-mark [size]="12" /> }
      <span class="id">{{ label() }}</span>
      @if (planning()) { <span class="meta plan">· Planning</span> }
      @if (isEpic()) {
        <span class="hmx-tag">EPIC</span>
        <span class="merged" title="Sub-tasks merged">{{ ticket().subtasksMerged ?? 0 }}/{{ ticket().subtaskIds?.length ?? 0 }}</span>
      }
      @if (elapsed(); as e) {
        <span class="meta time">{{ e }}</span>
      } @else if (ticket().state === 'review' && ticket().diffStat; as d) {
        <span class="meta diff">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }}&nbsp; <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></span>
      } @else if (completedIn(); as c) {
        <span class="meta completed" [title]="'Completed in ' + c">{{ c }}</span>
      } @else if (ticket().waiting && ticket().startsAfter != null) {
        <span class="meta wait">after T-{{ ticket().startsAfter }}</span>
      }
    </div>
    @if (ticket().naming) { <div class="title naming" [title]="ticket().title">Naming…</div> } @else { <div class="title">{{ ticket().title }}</div> }
    @if (ticket().state === 'blocked') {
      <div class="line needs" [title]="ticket().blockedDetail ?? ''">Needs you@if (ticket().blockedDetail; as d) { — <span class="ask">{{ d }}</span> }</div>
    } @else if (ticket().state === 'review' && ticket().reviewQueuePosition; as q) {
      <div class="line reviewing queued">In review queue · #{{ q }}</div>
    } @else if (reviewing()) {
      <div class="line reviewing">Reviewing…{{ round() > 1 ? ' round ' + round() + '/' + rounds() : '' }}</div>
    } @else if (ticket().state === 'review' && ticket().lastError; as e) {
      <div class="line err" [title]="e">Merge failed: {{ e }}</div>
    } @else if (problems(); as p) {
      <div class="line err problems" [title]="conflicts().join('\n')">{{ p }}</div>
    } @else if (limitLine(); as l) {
      <div class="line">{{ l }}</div>
    } @else if (subLine(); as s) {
      <div class="line">{{ s }}</div>
    } @else if (ticket().progress && ticket().state === 'in_progress') {
      <div class="line">{{ ticket().progress }}</div>
    } @else if (!planning() && tags(); as t) {
      <div class="line tags">{{ t }}</div>
    }
  `,
  styles: `
    :host {
      display: flex; flex-direction: column; gap: 5px; box-sizing: border-box; padding: 11px 13px; border-radius: 8px;
      background: var(--sidebar-bg); font-size: calc(12.5px * var(--text-scale, 1)); cursor: default;
      transition: background 120ms var(--ease);
    }
    :host(:hover) { background: var(--hover); }
    /* Being planned with Claude: an outline, not yet a solid card. */
    :host(.planning) { background: transparent; border: 1px dashed var(--border); padding: 10px 12px; }
    :host(.planning:hover) { background: var(--hover); }
    .meta.plan { margin-left: -3px; }
    .top { display: flex; align-items: center; gap: 7px; min-height: 15px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
    .merged { color: var(--text-2); }
    .meta { margin-left: auto; white-space: nowrap; }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .title.naming { color: var(--text-3); }
    .title { color: var(--text); line-height: 1.4; overflow-wrap: anywhere; }
    .line { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .needs { color: var(--st-needs-you); display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; white-space: normal; overflow-wrap: anywhere; }
    .needs .ask { color: var(--text-2); }
    .reviewing { color: var(--st-running); }
    .err { color: var(--danger); }
  `,
})
export class TicketCardComponent {
  readonly ticket = input.required<TicketDto>();
  /** Claude is planning it (a planner is open and the plan isn't approved). */
  readonly planning = input(false);
  /** Wall clock (ms), ticked by the board, for the running timer. */
  readonly now = input(0);
  /** The board's retry limit; null when unknown. */
  readonly maxRetries = input<number | null>(null);
  /**
   * When the ticket's agent last changed status (its tab timer's start), or
   * null when the agent isn't known. The card times from this so it matches the tab.
   */
  readonly agentSinceMs = input<number | null>(null);
  /** When the usage limit the ticket's agent waits for lifts (ms); null when it isn't waiting. */
  readonly agentLimitMs = input<number | null>(null);
  /** When this ticket can go on: its agent waits for the usage limit, or it is held in Backlog. */
  private readonly limitMs = computed(() => {
    const t = this.ticket();
    if (t.state === 'in_progress') return this.agentLimitMs();
    return t.state === 'backlog' && t.limitedUntil != null ? t.limitedUntil * 1000 : null;
  });
  protected readonly limitLine = computed(() => {
    const at = this.limitMs();
    return at === null ? '' : `Waiting for limit · ${formatWhen(at, this.now())}`;
  });
  protected readonly dot = computed(() => {
    const d = ticketDot(this.ticket());
    return d === 'running' && this.limitMs() !== null ? 'limited' : d;
  });
  protected readonly isEpic = computed(() => this.ticket().kind === 'epic');
  /** `T-90`, or `T-90.1` for the first sub-task of epic 90. */
  protected readonly label = computed(() => ticketLabel(this.ticket()));
  /** What a sub-task waiting on its lead is waiting for. */
  protected readonly subLine = computed(() => {
    const t = this.ticket();
    if (t.kind === 'epic' && t.state === 'in_progress' && t.subStatus === 'integrating') return 'Integrating · lead';
    if (t.parentId == null || t.state !== 'review') return '';
    if (t.subStatus === 'ready to merge') return 'Ready to merge · lead';
    if (t.subStatus === 'conflict') return 'Conflict · lead resolving';
    return '';
  });
  protected readonly elapsed = computed(() => {
    const t = this.ticket();
    if (t.state !== 'in_progress' && t.state !== 'blocked') return '';
    // `updatedMs` moves on every progress note, diff refresh or base check, so it
    // is only a fallback for when the agent's own clock isn't available.
    return formatElapsed(this.now() - (this.agentSinceMs() ?? t.updatedMs));
  });
  protected readonly completedIn = computed(() => {
    const t = this.ticket();
    return t.state === 'done' && t.activeMs ? formatDuration(t.activeMs) : '';
  });
  protected readonly reviewing = computed(() => this.ticket().state === 'review' && this.ticket().subStatus === 'reviewing');
  /** This review's number: the send-backs so far, plus this one. */
  protected readonly round = computed(() => (this.ticket().reviewRound ?? 0) + 1);
  /** Reviews a run gets at most: the allowed send-backs, plus the last. */
  protected readonly rounds = computed(() => (this.ticket().reviewMaxRounds ?? 0) + 1);
  protected readonly conflicts = computed(() => this.ticket().baseConflicts ?? []);
  /** Problems that need attention, collapsed to one line. */
  protected readonly problems = computed(() => {
    const t = this.ticket();
    const out: string[] = [];
    if (t.checksFailing) out.push('Checks failing');
    if (this.conflicts().length) {
      const rebase = t.state === 'in_progress' && t.rebaseStatus ? ` — rebase message ${t.rebaseStatus}` : '';
      out.push(`conflicts with ${t.baseBranch || 'base'}${rebase}`);
    }
    if (t.retries > 0) out.push(`retry ${t.retries}${this.maxRetries() === null ? '' : '/' + this.maxRetries()}`);
    if (!out.length) return '';
    out[0] = out[0][0].toUpperCase() + out[0].slice(1);
    return out.join(' · ');
  });
  /** Quiet provenance: who made it, whether it is still a draft. */
  protected readonly tags = computed(() => {
    const t = this.ticket();
    const out: string[] = [];
    if (t.state === 'review' && t.reviewVerdict === 'pass') out.push('Reviewer passed');
    if (t.state === 'review' && t.reviewVerdict === 'gave_up') out.push('Reviewer gave up');
    if (t.state === 'review' && t.reviewVerdict === 'failed') out.push('Reviewer failed');
    if (t.createdByLabel) out.push(`From ${t.createdByLabel}`);
    if (t.proposed) out.push(out.length ? 'draft' : 'Draft');
    return out.join(' · ');
  });
}
