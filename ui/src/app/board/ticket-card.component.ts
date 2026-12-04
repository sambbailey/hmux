import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { TicketDto } from '../api.service';
import { formatDuration, formatElapsed } from '../elapsed';

/** The status dot colour a ticket state maps to (the tokens `status.ts` names). */
export function ticketDot(t: Pick<TicketDto, 'state'>): string {
  switch (t.state) {
    case 'in_progress': return 'running';
    case 'blocked': return 'needs_you';
    case 'review':
    case 'done': return 'done';
    default: return 'idle';
  }
}

/** One ticket on the board: id, title, status dot, progress, elapsed, diff stat, badges. */
@Component({
  selector: 'hmx-ticket-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class.blocked]': 'ticket().state === "blocked"' },
  template: `
    <div class="top">
      <span class="dot" [attr.data-status]="dot()" aria-hidden="true"></span>
      <span class="id mono">T-{{ ticket().id }}</span>
      @if (ticket().state === 'blocked') {
        <span class="needs">needs you</span>
      }
      @if (elapsed(); as e) {
        <span class="time mono">{{ e }}</span>
      }
    </div>
    <div class="title">{{ ticket().title }}</div>
    @if (ticket().state === 'blocked' && ticket().blockedDetail; as d) {
      <div class="line">{{ d }}</div>
    } @else if (ticket().progress; as p) {
      <div class="line">{{ p }}</div>
    }
    @if (ticket().state === 'review' && ticket().lastError; as e) {
      <div class="line err" [title]="e">Merge failed: {{ e }}</div>
    }
    @if (ticket().diffStat; as d) {
      <div class="diff mono">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></div>
    }
    @if (completedIn(); as c) {
      <div class="completed mono">Completed in {{ c }}</div>
    }
    @if (hasBadges()) {
      <div class="badges">
        @if (conflicts().length) {
          <span class="hmx-tag" style="--tag: var(--danger)" [title]="conflicts().join('\n')">conflicts with {{ ticket().baseBranch || 'base' }}</span>
        }
        @if (ticket().checksFailing) { <span class="hmx-tag" style="--tag: var(--danger)">checks failing</span> }
        @if (ticket().retries > 0) {
          <span class="hmx-tag">retries {{ ticket().retries }}{{ maxRetries() === null ? '' : '/' + maxRetries() }}</span>
        }
        @if (ticket().proposed) { <span class="hmx-tag">proposed</span> }
        @if (ticket().waiting && ticket().startsAfter != null) { <span class="hmx-tag">after T-{{ ticket().startsAfter }}</span> }
        @if (ticket().createdByLabel; as l) { <span class="hmx-tag">from {{ l }}</span> }
      </div>
    }
  `,
  styles: `
    :host {
      display: block; box-sizing: border-box; padding: 8px 10px; border: 1px solid var(--hairline); border-radius: 6px;
      background: var(--surface); font-size: calc(12.5px * var(--text-scale, 1)); cursor: default;
      transition: border-color 120ms var(--ease);
    }
    :host(:hover) { border-color: var(--border); }
    .top { display: flex; align-items: center; gap: 6px; min-height: 16px; }
    .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--st-idle); }
    .dot[data-status='running'] { background: var(--st-running); }
    .dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .dot[data-status='done'] { background: var(--st-done); }
    .id { color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .needs { color: var(--st-needs-you); font-size: calc(11.5px * var(--text-scale, 1)); }
    .time { margin-left: auto; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .title { margin-top: 4px; color: var(--text); overflow-wrap: anywhere; }
    .line { margin-top: 2px; color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .err { color: var(--danger); }
    .diff { margin-top: 4px; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .add { color: var(--st-done); }
    .del { color: var(--danger); }
    .completed { margin-top: 4px; text-align: right; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .badges { display: flex; flex-wrap: wrap; gap: 4px; margin-top: 6px; }
  `,
})
export class TicketCardComponent {
  readonly ticket = input.required<TicketDto>();
  /** Wall clock (ms), ticked by the board, for the running timer. */
  readonly now = input(0);
  /** The board's retry limit; null when unknown. */
  readonly maxRetries = input<number | null>(null);
  /**
   * When the ticket's agent last changed status (its tab timer's start), or
   * null when the agent isn't known. The card times from this so it matches the tab.
   */
  readonly agentSinceMs = input<number | null>(null);
  protected readonly dot = computed(() => ticketDot(this.ticket()));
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
  protected readonly conflicts = computed(() => this.ticket().baseConflicts ?? []);
  protected readonly hasBadges = computed(() => {
    const t = this.ticket();
    return this.conflicts().length > 0 || t.checksFailing || t.retries > 0 || t.proposed || !!t.waiting || !!t.createdByLabel;
  });
}
