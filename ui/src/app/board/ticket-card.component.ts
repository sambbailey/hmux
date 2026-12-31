import { checksLabel } from '../status';
import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { AutoPlanState, TicketDto } from '../api.service';
import { formatDuration, formatElapsed } from '../elapsed';
import { formatWhen } from '../usage';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { joinNames, waitProblem, waitsOf } from './waits';

/** Sent back on a full board: it goes on when a slot frees. */
export const SENT_BACK_LINE = 'Sent back, waiting for a slot';
/** Its question answered on a full board: it goes on with the answer when a slot frees. */
export const ANSWERED_LINE = 'Answered, waiting for a slot';
export function waitsForSlot(t: { state: string; subStatus?: string | null }): boolean {
  return (t.state === 'review' || t.state === 'in_progress') && t.subStatus === 'waiting for slot';
}

/** The one line of a ticket in Review whose checks still go, beside or after its review; null otherwise. */
export function reviewAndChecks(t: TicketDto): string | null {
  const both = t.subStatus === 'checking and reviewing';
  if (t.state !== 'review' || (!both && t.subStatus !== 'running checks')) return null;
  const review = !both ? 'Review passed' : t.reviewQueuePosition ? `In review queue #${t.reviewQueuePosition}` : 'Reviewing';
  const checks = t.checks?.state === 'running' ? 'checks running' : t.checks?.state === 'disk' ? 'checks waiting for disk space' : 'checks waiting';
  return `${review} · ${checks}`;
}

/** How hmux's own planning of a ticket reads on its card and page. */
export const AUTO_PLAN_WORDS: Record<AutoPlanState, string> = {
  queued: 'Waiting to be planned',
  planning: 'Planning',
  asking: 'Needs your answer',
  ready: 'Needs your approval',
  failed: 'Couldn’t plan',
};
/** Planning waits for the owner. */
const planStuck = (s: AutoPlanState | null | undefined) => s === 'asking' || s === 'ready' || s === 'failed';

/** The names of what a ticket still waits for. */
const openWaits = (t: TicketDto) => (t.waiting ? waitsOf(t).filter((w) => !w.done).map((w) => w.label) : []);

/** An unplanned ticket held back by what it starts after, not by the planner's queue. */
const waitsToBePlanned = (t: TicketDto) => t.autoPlan === 'queued' && openWaits(t).length > 0;

/** What the card and page say about hmux's planning; '' when it isn't hmux's to plan. */
export function autoPlanWords(t: TicketDto): string {
  if (waitsToBePlanned(t)) return `Waiting for ${joinNames(openWaits(t))}`;
  return t.autoPlan ? AUTO_PLAN_WORDS[t.autoPlan] : '';
}

/** The status dot colour a ticket state maps to (the tokens `status.ts` names). */
export function ticketDot(t: Pick<TicketDto, 'state' | 'autoPlan' | 'checks' | 'waitsFor'> & { subStatus?: string | null }): string {
  if (planStuck(t.autoPlan) || waitProblem(t)) return 'needs_you';
  if (t.checks && t.state !== 'blocked') return t.checks.state === 'running' ? 'checks' : 'limited';
  switch (t.state) {
    case 'in_progress': return t.subStatus === 'waiting for slot' ? 'idle' : 'running';
    case 'blocked': return 'needs_you';
    // A sub-task waiting on its lead (ready to merge, or mid-conflict) is not done.
    case 'review': return t.subStatus === 'proving' ? 'running' : t.subStatus === 'waiting for slot' || t.subStatus === 'running checks' || t.subStatus === 'checking and reviewing' || t.subStatus === 'ready to merge' || t.subStatus === 'conflict' || t.subStatus === 'waiting for main checkout' || t.subStatus === 'resolving conflict' || t.subStatus === 'waiting for you to apply' ? 'idle' : 'done';
    case 'done': return 'done';
    default: return 'idle';
  }
}

/** The last line of `text` with something on it. */
function lastLine(text: string): string {
  return text.split('\n').map((l) => l.trim()).filter(Boolean).pop() ?? '';
}

/** A Backlog ticket whose start failed before it had an agent: why, on its card. */
function startFailure(t: TicketDto): CardStatus | null {
  if (t.state !== 'backlog') return null;
  const detail = t.blockedDetail ?? '';
  if (t.blockedKind === 'start') return { text: `Couldn’t start: ${lastLine(detail)}`, kind: 'err', title: detail };
  if (t.blockedKind === 'disk') return { text: 'Waiting for disk space', kind: 'plain', title: detail };
  return null;
}

/** The card's status line: its words, and how they are coloured. */
interface CardStatus {
  text: string;
  kind: 'plain' | 'ok' | 'needs' | 'reviewing' | 'err';
  /** Tooltip, when it says more than the line. */
  title?: string;
}

/** `T-90` for a ticket, `T-90.1` for the first sub-task of epic 90. */
export function ticketLabel(t: Pick<TicketDto, 'id' | 'parentId' | 'subtaskIndex'>): string {
  return t.parentId != null && t.subtaskIndex != null ? `T-${t.parentId}.${t.subtaskIndex}` : `T-${t.id}`;
}

/** The label of the ticket with internal id `id`; `T-<id>` when the board doesn't have it. */
export function labelFor(id: number, t: TicketDto | null | undefined): string {
  return t ? ticketLabel(t) : `T-${id}`;
}

/**
 * One ticket on the board: the title, then who has it with the id on the right,
 * then one status line with one fact on the right (timer, diff stat or
 * completed-in; a problem takes the diff's room). A blocked ticket turns amber and shows its question. Only an
 * epic gets a bar: its merged count is real progress.
 * Mock: docs/design/ticket-card-mock.html (option B).
 */
@Component({
  selector: 'hmx-ticket-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ClaudeMarkComponent],
  host: { '[class.blocked]': 'ticket().state === "blocked" || stuck() || !!problem()', '[class.planning]': 'open()', '[class.away]': 'away()' },
  template: `
    @if (ticket().naming) { <div class="title naming" [title]="ticket().title">Naming…</div> } @else { <div class="title">{{ ticket().title }}</div> }
    <div class="row">
      @if (open() || hasAgent()) { <hmx-claude-mark [size]="12" /> }
      <span class="who" [class.none]="!open() && !hasAgent()">{{ who() }}@if (machine(); as m) { · {{ m }}}</span>
      @if (isEpic()) { <span class="hmx-tag">EPIC</span> }
      <span class="id mono">{{ label() }}</span>
    </div>
    @if (ask(); as d) { <div class="ask" [title]="d">{{ d }}</div> }
    @if (status(); as s) {
      <div class="row">
        @if (s.kind === 'ok') {
          <svg class="tick" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>
        } @else if (there()) {
          <span class="dot" data-status="there" aria-hidden="true"></span>
        } @else if (dot() === 'running' || dot() === 'needs_you' || dot() === 'limited' || dot() === 'checks') {
          <span class="dot" [attr.data-status]="dot()" aria-hidden="true"></span>
        }
        <span class="line" [attr.data-kind]="s.kind" [title]="s.title ?? s.text">{{ s.text }}</span>
        @if (elapsed(); as e) {
          <span class="meta mono time">{{ e }}</span>
        } @else if (ticket().state === 'review' && s.kind !== 'err' && ticket().diffStat; as d) {
          <span class="meta mono diff">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }}&nbsp; <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></span>
        } @else if (completedIn(); as c) {
          <span class="meta mono completed" [title]="'Completed in ' + c">{{ c }}</span>
        }
      </div>
    }
    @if (merged(); as m) {
      @if (ticket().state === 'in_progress' || ticket().state === 'blocked') {
        <div class="bar" aria-hidden="true"><i [style.width.%]="(100 * m[0]) / m[1]"></i></div>
      }
    }
  `,
  styles: `
    :host {
      display: flex; flex-direction: column; gap: 5px; box-sizing: border-box; padding: 10px 12px; border-radius: 8px;
      background: var(--surface); border: 1px solid var(--border); font-size: calc(12px * var(--text-scale, 1)); cursor: default;
      transition: border-color 120ms var(--ease);
    }
    :host(:hover) { border-color: var(--field-border); }
    :host(.blocked) { background: var(--needs-you-bg); border-color: var(--needs-you-line); }
    /* Its machine can't be reached. */
    :host(.away) { opacity: 0.45; }
    /* Being planned with Claude: an outline, not yet a solid card. */
    :host(.planning) { background: transparent; border-style: dashed; }
    .title { color: var(--text); font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; line-height: 1.4; overflow-wrap: anywhere; }
    .title.naming { color: var(--text-3); }
    .row { display: flex; align-items: center; gap: 7px; min-height: 16px; min-width: 0; color: var(--text-3); }
    .who { min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-2); white-space: nowrap; }
    .who.none { color: var(--text-3); }
    .id, .meta { flex: none; margin-left: auto; white-space: nowrap; font-size: calc(11px * var(--text-scale, 1)); }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
    .dot[data-status='there'] { background: var(--st-done); }
    .dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
    /* Its checks run: a plain pulsing dot, as on its agent's tab. */
    .dot[data-status='checks'] { animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .dot[data-status='checks'] { animation: none; } }
    .line { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .line[data-kind='needs'] { color: var(--st-needs-you); }
    .line[data-kind='err'] { color: var(--danger); }
    .tick { flex: none; }
    .tick, .line[data-kind='ok'], .add { color: var(--st-done); }
    .del { margin-left: 6px; color: var(--danger); }
    .ask { color: var(--text-2); line-height: 1.4; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
    .bar { height: 2px; margin-top: 3px; border-radius: 1px; background: var(--border); overflow: hidden; }
    .bar i { display: block; height: 100%; background: var(--text-2); }
  `,
})
export class TicketCardComponent {
  readonly ticket = input.required<TicketDto>();
  /** The machine it lives on; '' when the workspace isn't linked. */
  readonly machine = input('');
  /** Its machine can't be reached. */
  readonly away = input(false);
  /** The remote's name while its merged work is not on this Mac yet. */
  readonly unbrought = input('');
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
    if (at !== null) return `Waiting for limit · ${formatWhen(at, this.now())}`;
    const t = this.ticket();
    return t.state === 'backlog' && t.waitingForDisk ? 'Waiting for disk space' : '';
  });
  protected readonly dot = computed(() => {
    if (this.ticket().proof === 'queued') return 'idle';
    const d = ticketDot(this.ticket());
    return d === 'running' && this.limitMs() !== null ? 'limited' : d;
  });
  /** Merged, but only on the remote so far. */
  protected readonly there = computed(() => this.ticket().state === 'done' && !!this.unbrought() && !this.ticket().moving);
  protected readonly stuck = computed(() => planStuck(this.ticket().autoPlan));
  /** A wait that will not finish by itself: why the owner is needed. */
  protected readonly problem = computed(() => waitProblem(this.ticket()));
  /** A planning chat is at work on it; one that only waits or has finished doesn't count. */
  protected readonly open = computed(() => this.planning() && (this.ticket().autoPlan ?? 'planning') === 'planning');
  /** The question it waits on. */
  protected readonly ask = computed(() => {
    const t = this.ticket();
    return t.state === 'blocked' ? t.blockedDetail : (this.problem() ?? t.autoPlanQuestion);
  });
  protected readonly isEpic = computed(() => this.ticket().kind === 'epic');
  /** `T-90`, or `T-90.1` for the first sub-task of epic 90. */
  protected readonly label = computed(() => ticketLabel(this.ticket()));
  protected readonly hasAgent = computed(() => !!this.ticket().agentId && this.ticket().state !== 'backlog');
  /** Who has the ticket now. Ticket agents are always hmux's own Claude tabs. */
  protected readonly who = computed(() => {
    if (this.open()) return 'Planning';
    if (!this.hasAgent()) return this.ticket().state === 'backlog' ? 'Not started' : 'No agent';
    if (this.proofRunning()) return 'Proof';
    if (this.reviewing() && !this.ticket().reviewQueuePosition) return 'Reviewer';
    return this.isEpic() ? 'Lead' : 'Claude';
  });
  /** Epic only: [sub-tasks merged, sub-tasks]; null without sub-tasks. */
  protected readonly merged = computed<[number, number] | null>(() => {
    const t = this.ticket();
    const total = t.subtaskIds?.length ?? 0;
    return t.kind === 'epic' && total ? [t.subtasksMerged ?? 0, total] : null;
  });
  /** The one status line, most urgent first; null when there is nothing to say. */
  protected readonly status = computed<CardStatus | null>(() => {
    const t = this.ticket();
    if (t.moving) return { text: `${t.moving.out ? 'Moving to' : 'Arriving from'} ${t.moving.machine}`, kind: 'plain' };
    if (t.state === 'blocked' || this.problem()) return { text: 'Needs you', kind: 'needs' };
    if (t.autoPlan && this.stuck()) return { text: autoPlanWords(t), kind: 'needs' };
    // Before the problems: an earlier failure or retry must not hide what happens now.
    const both = reviewAndChecks(t);
    if (both) {
      const round = this.round() > 1 ? `Review round ${this.round()}/${this.rounds()}` : '';
      const title = [t.checks && checksLabel(t.checks), round, this.problems(), ...this.conflicts()].filter(Boolean).join('\n');
      return { text: both, kind: 'plain', title: title || undefined };
    }
    if (t.checks) return { text: checksLabel(t.checks), kind: 'plain', title: [this.problems(), ...this.conflicts()].filter(Boolean).join('\n') || undefined };
    if (waitsForSlot(t)) return { text: t.state === 'in_progress' ? ANSWERED_LINE : SENT_BACK_LINE, kind: 'plain' };
    if (t.state === 'review' && t.reviewQueuePosition) return { text: `In review queue · #${t.reviewQueuePosition}`, kind: 'reviewing' };
    if (this.reviewing()) return { text: `Reviewing…${this.round() > 1 ? ` round ${this.round()}/${this.rounds()}` : ''}`, kind: 'reviewing' };
    if (t.state === 'review' && t.lastError) return { text: `Merge failed: ${t.lastError}`, kind: 'err' };
    if (t.proof === 'queued') return { text: 'Waiting to prove', kind: 'plain' };
    if (t.proof === 'proving') {
      const p = t.proofProgress;
      return { text: p ? `Proving · ${p[0]} of ${p[1]}` : 'Proving', kind: 'plain' };
    }
    if (t.state === 'review' && t.proof === 'held') return { text: 'Waits for you to check', kind: 'needs' };
    if (t.state === 'review' && t.proof === 'failed') return { text: 'Proof couldn’t run', kind: 'err' };
    if (t.state === 'review' && t.proof === 'gave_up') return { text: 'Proof gave up', kind: 'err' };
    // Merged work has no problems left to act on.
    if (t.state === 'done') {
      const on = this.unbrought();
      if (on) {
        const how = t.proof === 'proved' ? ' · proved' : t.proof === 'partly' ? ' · not fully proved' : '';
        return { text: `Merged on ${on}${how}`, kind: 'plain' };
      }
      if (t.proof === 'proved') return { text: 'Merged · proved', kind: 'ok' };
      if (t.proof === 'partly') return { text: 'Merged · not fully proved', kind: 'plain' };
      return { text: 'Merged', kind: 'ok' };
    }
    const failed = startFailure(t);
    if (failed) return failed;
    const problems = this.problems();
    if (problems) return { text: problems, kind: 'err', title: [problems, ...this.conflicts()].join('\n') };
    const plain = this.limitLine() || this.subLine();
    if (plain) return { text: plain, kind: 'plain' };
    const m = this.merged();
    const count = m ? `${m[0]} of ${m[1]} merged` : '';
    if (t.checksQueued) return { text: 'Waiting to run checks', kind: 'plain' };
    if (t.state === 'in_progress') return { text: [count, t.progress].filter(Boolean).join(' · ') || 'Running', kind: 'plain' };
    // The top row already says Planning while the planner works.
    if (this.open()) return null;
    const text = [count, this.tags()].filter(Boolean).join(' · ');
    if (text) return { text, kind: t.state === 'review' && t.reviewVerdict === 'pass' ? 'ok' : 'plain' };
    return t.state === 'review' ? { text: 'Ready for review', kind: 'plain' } : null;
  });
  /** What a sub-task waiting on its lead is waiting for. */
  protected readonly subLine = computed(() => {
    const t = this.ticket();
    if (t.kind === 'epic' && t.state === 'in_progress' && t.subStatus === 'integrating') return 'Integrating · lead';
    if (t.parentId == null || t.state !== 'review') return '';
    if (t.subStatus === 'ready to merge') return 'Ready to merge · lead';
    if (t.subStatus === 'conflict') return 'Conflict · lead resolving';
    if (t.subStatus === 'resolving conflict') return 'Resolving conflict · merger';
    if (t.subStatus === 'waiting for you to apply') return 'Merger result · apply it';
    return '';
  });
  protected readonly elapsed = computed(() => {
    const t = this.ticket();
    if (this.away()) return '';
    if (t.checks && t.state !== 'blocked') return formatElapsed(this.now() - t.checks.sinceMs);
    if (t.state !== 'in_progress' && t.state !== 'blocked') return '';
    if (waitsForSlot(t)) return '';
    // `updatedMs` moves on every progress note, diff refresh or base check, so it
    // is only a fallback for when the agent's own clock isn't available.
    return formatElapsed(this.now() - (this.agentSinceMs() ?? t.updatedMs));
  });
  protected readonly completedIn = computed(() => {
    const t = this.ticket();
    return t.state === 'done' && t.activeMs ? formatDuration(t.activeMs) : '';
  });
  private readonly proofRunning = computed(() => this.ticket().proof === 'queued' || this.ticket().proof === 'proving');
  protected readonly reviewing = computed(() => this.ticket().state === 'review' && (this.ticket().subStatus === 'reviewing' || this.ticket().subStatus === 'checking and reviewing'));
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
  /** Quiet facts: what it waits for, how its review ended, who made it, whether it is still a draft. */
  protected readonly tags = computed(() => {
    const t = this.ticket();
    const out: string[] = [];
    if (t.autoPlan) out.push(autoPlanWords(t));
    const open = openWaits(t);
    if (open.length && !waitsToBePlanned(t)) {
      out.push(`After ${joinNames(open)}`);
      const done = waitsOf(t).filter((w) => w.done).map((w) => w.label);
      if (done.length) out.push(`${joinNames(done)} finished`);
    }
    if (t.state === 'review' && t.reviewVerdict === 'pass') out.push('Reviewer passed');
    if (t.state === 'review' && t.reviewVerdict === 'gave_up') out.push('Reviewer gave up');
    if (t.state === 'review' && t.reviewVerdict === 'failed') out.push('Reviewer failed');
    if (t.createdByLabel) out.push(`From ${t.createdByLabel}`);
    // Where planning stands says more than that it is a draft.
    if (t.proposed && !t.autoPlan) out.push(out.length ? 'draft' : 'Draft');
    return out.join(' · ');
  });
}
