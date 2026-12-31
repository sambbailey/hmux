import { RunsOnComponent } from './runs-on.component';
import { checksLabel } from '../status';
import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, effect, inject, input, output, signal, untracked } from '@angular/core';
import { AcpTabState, HmuxApi, TicketCheckDto, TicketDetailDto, TicketDto, TicketEventDto, AskOptionDto } from '../api.service';
import { formatDuration, formatElapsed } from '../elapsed';
import { renderMarkdown } from '../markdown';
import { ANSWERED_LINE, reviewAndChecks, ticketDot, ticketLabel, waitsForSlot } from './ticket-card.component';
import { TicketCommitsComponent } from './ticket-commits.component';
import { isTextField } from './ticket-nav.component';
import { TicketBarComponent } from './ticket-bar.component';
import { MergeResultComponent } from './merge-result.component';
import { ProofSectionComponent } from './proof-section.component';
import { CopyReportComponent } from './copy-report.component';
import { PlanStepsComponent } from './plan-steps.component';
import { joinNames, nameGap, waitsOf } from './waits';
import { ModelPickComponent, modelName } from './model-pick.component';
import { NeedsYouComponent } from './needs-you.component';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';

export function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Checks, a review or a merge are in flight; the backend refuses reset/delete until they end. */
export function isBusy(t: TicketDto): boolean {
  return t.subStatus === 'running checks' || t.subStatus === 'checking and reviewing' || t.subStatus === 'merging' || t.subStatus === 'reviewing' || t.subStatus === 'resolving conflict';
}

function str(payload: unknown, key: string): string {
  const v = (payload as Record<string, unknown> | null)?.[key];
  return typeof v === 'string' ? v : '';
}

function num(payload: unknown, key: string): number | string {
  const v = (payload as Record<string, unknown> | null)?.[key];
  return typeof v === 'number' ? v : '?';
}

function strs(payload: unknown, key: string): string {
  const v = (payload as Record<string, unknown> | null)?.[key];
  return Array.isArray(v) ? v.filter((x) => typeof x === 'string').join(', ') : '';
}

/** What each board tool did, for a chat on a linked Mac. */
const LINKED_DID: Record<string, string> = {
  board_create: 'Created', board_schedule_run_now: 'Created', board_update: 'Edited', board_answer: 'Answered',
  board_approve_plan: 'Plan approved', board_start: 'Started', board_resume: 'Resumed', board_move: 'Moved',
  board_send_back: 'Sent back', board_approve: 'Approved', board_reset: 'Reset',
};

/** One timeline line for a ticket event: a short label and optional detail text. */
export function eventLine(e: TicketEventDto): { label: string; detail: string } {
  const p = e.payload;
  switch (e.kind) {
    case 'state': return { label: `${str(p, 'from')} → ${str(p, 'to')}`, detail: str(p, 'reason') };
    case 'progress': return { label: 'Progress', detail: str(p, 'text') };
    case 'wait_merged': return { label: 'Branch merged', detail: str(p, 'branch') };
    case 'wait_gone': return { label: 'Branch deleted', detail: str(p, 'reason') };
    case 'ask': return { label: str(p, 'must_ask_label') ? `Must ask · ${str(p, 'must_ask_label')}` : 'Asked', detail: str(p, 'question') };
    case 'answer': return { label: 'Answered', detail: str(p, 'answer') };
    case 'decided': return { label: `Agent decided (level ${num(p, 'level')})`, detail: `${str(p, 'question')}\n${str(p, 'decision')}` };
    case 'plan_change_applied': return { label: `Plan updated (level ${num(p, 'level')})`, detail: `Step ${num(p, 'n')}: ${str(p, 'reason')}` };
    case 'submit': return { label: 'Submitted', detail: str(p, 'summary') };
    case 'submit_rejected': return { label: 'Submit rejected', detail: str(p, 'reason') };
    case 'send_back': return { label: 'Sent back', detail: str(p, 'notes') };
    case 'linked_chat': return { label: `${LINKED_DID[str(p, 'tool')] ?? 'Changed'} by a chat on the linked Mac`, detail: '' };
    case 'review_pass': return { label: 'Reviewer passed', detail: str(p, 'summary') };
    case 'review_send_back': return { label: `Reviewer sent back (round ${num(p, 'round')}/${num(p, 'max_rounds')})`, detail: str(p, 'notes') };
    case 'review_gave_up': return { label: 'Reviewer gave up: send-back limit reached', detail: str(p, 'notes') };
    case 'reviewer_failed': return { label: 'Reviewer failed', detail: str(p, 'error') };
    case 'review_raised': return { label: `Reviewer raised ${str(p, 'label') || `T-${num(p, 'ticket')}`}`, detail: '' };
    case 'checks_passed': return { label: 'Checks passed', detail: '' };
    case 'checks_failed': return { label: 'Checks failed', detail: str(p, 'output_tail') };
    case 'checks_skipped': return { label: 'Checks skipped', detail: str(p, 'reason') };
    case 'approve': return { label: (p as Record<string, unknown> | null)?.['without_proof'] ? 'Approved without proof' : 'Approved', detail: '' };
    case 'proof_pass': {
      const outcome = str(p, 'outcome');
      const label = outcome === 'partly' ? 'Proof: not fully proved' : outcome === 'nothing_to_run' ? 'Proof: nothing to run' : 'Proof passed';
      return { label, detail: str(p, 'reason') };
    }
    case 'proof_held': return { label: 'Proof: waits for you', detail: str(p, 'why') };
    case 'proof_send_back': {
      const round = (p as Record<string, unknown> | null)?.['round'];
      return { label: round ? `Proof sent back (round ${num(p, 'round')}/${num(p, 'max_rounds')})` : 'Proof sent back', detail: str(p, 'notes') };
    }
    case 'proof_gave_up': return { label: 'Proof gave up: round limit reached', detail: str(p, 'notes') };
    case 'proof_failed': return { label: 'Proof couldn’t run', detail: str(p, 'error') };
    case 'merge_error': return { label: 'Merge failed', detail: str(p, 'error') };
    case 'branch_changed': return { label: 'Branch changed after review: reviewing again', detail: str(p, 'error') };
    case 'merge_waiting': return { label: 'Waiting for main checkout', detail: str(p, 'error') };
    case 'merge_conflict': return { label: 'Merge conflict', detail: str(p, 'error') };
    case 'behind_base': return { label: 'Behind base branch', detail: '' };
    case 'base_conflict': return { label: 'Conflicts with base', detail: strs(p, 'paths') };
    case 'rebase_queued': return { label: 'Rebase message queued', detail: strs(p, 'paths') };
    case 'rebase_sent': return { label: (p as Record<string, unknown> | null)?.['steered'] ? 'Rebase message steered in' : 'Rebase message sent', detail: strs(p, 'paths') };
    case 'base_conflict_sent_back': return { label: 'Sent back to rebase', detail: strs(p, 'paths') };
    case 'caught_up': return { label: `Merged ${str(p, 'base') || 'base'} in`, detail: '' };
    case 'advisor_escalated': return { label: `Escalated to ${str(p, 'to')}`, detail: `${str(p, 'reason')} (was ${str(p, 'from')})` };
    case 'advisor_escalation_failed': return { label: `Escalation to ${str(p, 'to')} failed`, detail: `${str(p, 'error')} (${str(p, 'reason')}); tries again at the next trigger` };
    case 'model_started': {
      const by = str(p, 'by');
      const detail = by === 'planner' ? `Picked by the planner: ${str(p, 'reason')}` : by === 'owner' ? 'Picked by you' : by === 'default' ? 'Base model: no pick in the plan' : "From the board's settings";
      return { label: `Started on ${str(p, 'model') ? modelName(str(p, 'model')) : 'the default model'}`, detail };
    }
    case 'model_picked': return { label: `Model picked: ${str(p, 'tier')}`, detail: str(p, 'reason') || 'Picked by you' };
    case 'nudge': return { label: 'Nudged', detail: '' };
    case 'error': return { label: 'Error', detail: str(p, 'error') };
    default: return { label: e.kind.replace(/_/g, ' '), detail: '' };
  }
}

export function checkSummary(c: TicketCheckDto): string {
  if (c.timedOut) return 'Checks timed out';
  return c.exitCode === 0 ? 'Checks passed' : `Checks failed (exit ${c.exitCode ?? '?'})`;
}

/** Styles the ticket and review drawers share. */
export const DRAWER_STYLES = `
  :host {
    outline: none; display: flex; flex-direction: column; min-height: 0; overflow: hidden; box-sizing: border-box;
    width: min(820px, 100% - 48px); max-height: calc(100% - 96px);
    background: var(--pop-bg); border: 1px solid var(--border); border-radius: 20px; box-shadow: var(--shadow-pop);
    font-size: calc(14px * var(--text-scale, 1));
  }
  :host([data-plan='open']) { width: min(1280px, 100% - 48px); height: calc(100% - 96px); }
  :host([data-layout='page']) { width: 100%; height: 100%; max-height: none; border: 0; border-radius: 0; box-shadow: none; background: var(--pane-bg); }
  button { font: inherit; color: inherit; cursor: default; }
  .head { flex: none; display: flex; align-items: center; gap: 8px; min-height: 56px; padding: 10px 14px 0 32px; box-sizing: border-box; }
  .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-running); }
  .dot[data-status='needs_you'] { background: var(--st-needs-you); }
  .dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
  .dot[data-status='checks'] { animation: pulse 1.8s ease-in-out infinite; }
  @keyframes pulse { 50% { opacity: 0.3; } }
  @media (prefers-reduced-motion: reduce) { .dot[data-status='checks'] { animation: none; } }
  .id { color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
  .hints { flex: none; display: flex; align-items: center; gap: 6px; min-height: 44px; padding: 0 32px; border-top: 1px solid var(--hairline); color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
  .kbd { font-family: var(--font-mono); font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); background: var(--selected); border-radius: 6px; padding: 2px 6px; }
  .hero { flex: none; display: flex; flex-direction: column; gap: 14px; padding: 6px 32px 0; }
  .title { margin: 0; font-size: calc(25px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; letter-spacing: -0.01em; color: var(--text); overflow-wrap: anywhere; }
  .tabs { display: flex; gap: 20px; border-bottom: 1px solid var(--hairline); }
  .tab { margin-bottom: -1px; padding: 0 0 9px; border: 0; border-bottom: 1.5px solid transparent; background: transparent; color: var(--text-3); font-size: calc(14px * var(--text-scale, 1)); }
  .tab:hover { color: var(--text-2); }
  .tab[aria-selected='true'] { border-bottom-color: var(--text); color: var(--text); }
  .tab .n { color: var(--text-3); margin-left: 3px; }
  .cols { flex: 1; min-height: 0; display: flex; }
  .body { flex: 1; min-width: 0; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 24px; padding: 24px 32px 32px; }
  .rail { flex: none; width: 240px; box-sizing: border-box; overflow-y: auto; display: flex; flex-direction: column; gap: 18px; padding: 24px 22px; border-left: 1px solid var(--hairline); }
  .field { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .fk { color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
  .fv { display: flex; align-items: center; gap: 6px; min-width: 0; color: var(--text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* The checks' words and time are longer than the rail is wide. */
  .fv.wrap { white-space: normal; }
  .fv.bad, .del { color: var(--danger); }
  .add { color: var(--st-done); }
  :host([data-layout='page']) .hero, :host([data-layout='page']) .cols { width: 100%; max-width: 1040px; margin: 0 auto; box-sizing: border-box; }
  :host([data-layout='page']) .head { width: 100%; max-width: 1040px; margin: 0 auto; }
  :host([data-layout='page']) .title { font-size: calc(28px * var(--text-scale, 1)); }
  .no-check { font-size: 12px; line-height: 1.4; }
  .foot { display: flex; flex-direction: column; align-items: stretch; gap: 6px; margin-top: 8px; }
  .foot .spacer { display: none; }
  .sec-title { margin: 0 0 8px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
  .btn {
    min-height: 32px; padding: 0 14px; border: 0; border-radius: 8px; background: var(--selected);
    color: var(--text); font-size: calc(13px * var(--text-scale, 1));
  }
  .btn:hover:not(:disabled) { background: var(--hover-strong); }
  .btn:disabled { opacity: 0.4; }
  .btn.primary { background: var(--primary-bg); color: var(--primary-fg); font-weight: 500; }
  .btn.primary:hover:not(:disabled) { background: var(--primary-bg); color: var(--primary-fg); }
  .btn.danger { background: transparent; color: var(--danger); }
  .btn.danger:hover:not(:disabled) { background: var(--hover); }
  .spacer { flex: 1; }
  .error { color: var(--danger); overflow-wrap: anywhere; }
  .muted { color: var(--text-3); }
  .mono { font-family: var(--font-mono); }
  .now { display: flex; align-items: center; gap: 10px; padding: 11px 14px; border-radius: 12px; background: var(--hover); color: var(--text); }
  pre {
    margin: 6px 0 0; padding: 8px 10px; max-height: 240px; overflow: auto; background: var(--pane-bg); border-radius: 6px;
    font-family: var(--font-mono); font-size: calc(13px * var(--text-scale, 1)); color: var(--text-2); white-space: pre-wrap; overflow-wrap: anywhere;
  }
  details > summary { color: var(--text-2); cursor: default; }
  textarea {
    width: 100%; box-sizing: border-box; padding: 8px 12px; color: var(--text); background: var(--pane-bg);
    border: 1px solid var(--hairline); border-radius: 12px; font: inherit; resize: vertical;
  }
  textarea:focus { border-color: var(--focus-border); outline: none; box-shadow: 0 0 0 3px var(--focus-ring); }
  button:focus-visible, summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  .page { flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column; container: ticketpage / inline-size; }
  .rtitle { display: none; margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; line-height: 1.35; color: var(--text); overflow-wrap: anywhere; }
  @container ticketpage (max-width: 720px) {
    .hero { padding-left: 16px; padding-right: 16px; }
    .cols { flex-direction: column; overflow-y: auto; }
    .body { flex: none; overflow: visible; padding: 20px 16px 24px; }
    .rail { order: -1; width: 100%; flex-direction: row; flex-wrap: wrap; gap: 10px 24px; padding: 16px; overflow: visible; border-left: 0; border-bottom: 1px solid var(--hairline); }
    .rtitle, .rail > .muted { flex: 1 0 100%; }
    .rtitle { display: block; }
    .field { max-width: 100%; }
  }
`;

const STATE_LABEL: Record<string, string> = { backlog: 'Backlog', in_progress: 'In progress', blocked: 'Needs you', review: 'Review', done: 'Done' };
/** `In progress`, `Review`… for the panel's meta line. */
export function stateLabel(state: string): string {
  return STATE_LABEL[state] ?? state;
}


/**
 * A ticket's side panel (any state but a Review card, which gets the review
 * drawer): description, history, latest check output, the question the agent
 * is blocked on, and the ticket's actions. Reloads whenever the board row
 * changes.
 */
@Component({
  selector: 'hmx-ticket-drawer',
  imports: [NeedsYouComponent, CopyReportComponent, MergeResultComponent, ProofSectionComponent, TicketBarComponent, TicketCommitsComponent, PlanStepsComponent, ModelPickComponent, ConfirmDialogComponent, RunsOnComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', role: 'dialog', '[attr.aria-label]': '"Ticket T-" + ticket().id', '(keydown.escape)': 'onEscape($event)', '(keydown)': 'onKey($event)', '[attr.data-layout]': '"page"' },
  template: `
    <hmx-ticket-bar [label]="labelOf(ticket())" [title]="ticket().title" [state]="label()" [dot]="dot()" (closed)="closed.emit()">
      @if (ticket().state !== 'backlog') {
        <hmx-copy-report barMore data-keep-open [workspaceId]="workspaceId()" [ticketId]="ticket().id" />
      }
      @if (isBacklog() && !editing() && ticket().proposed) {
        <button barMore type="button" class="hmx-gbtn" title="Queue it: it can start without you pressing Start" [disabled]="busy()" (click)="ready()">Mark ready</button>
      }
      @if (isBacklog() && !editing()) {
        <button barMore type="button" class="hmx-gbtn" [disabled]="busy()" (click)="startEdit()">Edit</button>
      }
      @if (ticket().state !== 'backlog' && ticket().state !== 'done') {
        <button barMore type="button" class="hmx-gbtn" (click)="confirming.set('reset')">Reset</button>
      }
      @if (canDelete()) {
        <button barMore type="button" class="hmx-gbtn bar-danger" (click)="confirming.set('delete')">Delete</button>
      }
      @if (isBacklog() && !editing()) {
        <button type="button" class="hmx-gbtn primary" [disabled]="busy() || noSubtasks()" [attr.title]="noSubtasks() ? 'Add sub-tasks first' : null" (click)="start()">Start</button>
      }
    </hmx-ticket-bar>
    <div class="page">
    @if (ticket().branch) {
      <div class="hero">
        <div class="tabs" role="tablist" aria-label="Ticket sections">
          <button type="button" role="tab" class="tab" [attr.aria-selected]="tab() === 'overview'" (click)="tab.set('overview')">Overview</button>
          <button type="button" role="tab" class="tab" [attr.aria-selected]="tab() === 'commits'" (click)="tab.set('commits')">Commits</button>
        </div>
      </div>
    }
    <div class="cols">
    <div class="body main">
      @if (parent(); as p) {
        <div class="part-of muted">Part of <button type="button" class="link mono" (click)="openTicket.emit(p.id)">T-{{ p.id }} {{ p.title }}</button></div>
      }
      @if (loadError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
      @if (tab() === 'commits' && ticket().branch) {
        <hmx-ticket-commits [workspaceId]="workspaceId()" [ticketId]="ticket().id" [branch]="ticket().branch" [version]="ticket().updatedMs" />
      } @else {
      @if (ticket().state === 'blocked') {
        <section class="blocked">
          @if (ticket().blockedKind === 'permission' && permission(); as p) {
            <h3 class="sec-title">Needs you</h3>
            <div class="q">Allow Claude to <b>{{ p.title }}</b>?</div>
            <div class="actions">
              @for (o of p.options; track o.id; let i = $index) {
                <button type="button" class="btn" [class.primary]="i === 0" [class.danger]="o.kind.startsWith('reject')" (click)="decide(p.request_id, o.id)">{{ o.label }}</button>
              }
            </div>
          } @else if (ticket().blockedKind === 'ask') {
            <hmx-needs-you [question]="ask().question" [mustAsk]="ask().mustAsk" [detail]="ask().detail" [file]="ask().file" [approval]="ask().approval" [options]="ask().options" [source]="{ workspaceId: workspaceId(), id: ticket().id }" [busy]="busy()" [canResume]="true"
              (answer)="sendAnswer($event)" (resume)="resume(false)" (open)="openFile()" />
          } @else {
            <h3 class="sec-title">Needs you</h3>
            @if (ticket().blockedDetail; as d) {
              <div class="q">{{ d }}</div>
            }
            <textarea class="note" rows="2" placeholder="Note for the agent (optional)" aria-label="Note" spellcheck="false"
              [value]="note()" (input)="note.set($any($event.target).value)"></textarea>
            <div class="actions"><button type="button" class="btn primary" [disabled]="busy()" (click)="resume(true)">Resume</button></div>
          }
        </section>
      }
      @if (ticket().state === 'backlog' && (ticket().blockedKind === 'start' || ticket().blockedKind === 'disk')) {
        <section class="blocked start-failed">
          <h3 class="sec-title">{{ ticket().blockedKind === 'disk' ? 'Waiting for disk space' : 'Couldn’t start' }}</h3>
          @if (ticket().blockedDetail; as d) {
            <div class="q">{{ d }}</div>
          }
        </section>
      }
      @if (ticket().state !== 'backlog') {
        <hmx-merge-result [workspaceId]="workspaceId()" [ticketId]="ticket().id" [version]="ticket().updatedMs" />
        <hmx-proof-section [workspaceId]="workspaceId()" [ticketId]="ticket().id" [version]="ticket().updatedMs" (openTicket)="openTicket.emit($event)" />
      }
      @if (ticket().state === 'in_progress' && ticket().progress; as p) {
        <div class="now"><span class="dot" aria-hidden="true"></span>{{ p }}</div>
      }
      @if (ticket().state !== 'backlog' && plan().length) {
        <section class="plan-sec">
          <h3 class="sec-title">Plan</h3>
          <hmx-plan-steps mode="building" [steps]="livePlan()" [subtasks]="subtasks()" [change]="changeOpen() ? ticket().planChange : null" (approveChange)="approveChange()" (reply)="focusAnswer()" />
        </section>
      }
      @if (ticket().state === 'backlog' && ticket().modelPick && plan().length) {
        <section>
          <h3 class="sec-title">Starts on</h3>
          <hmx-model-pick [workspaceId]="workspaceId()" [ticket]="ticket()" />
        </section>
      }
      @if (answeredWaiting()) {
        <section class="waiting">
          <span>{{ answeredLine }}</span>
          <button type="button" class="btn" [disabled]="busy()" (click)="startNow()">Start now</button>
        </section>
      }
      @if (waitingFor(); as w) {
        <section class="waiting">
          <span class="names" [title]="w.title">Starts after @for (n of w.names; track n.wait.label) {{{ n.gap }}@if (n.wait.ticketId; as id) {<button type="button" class="link mono" (click)="openTicket.emit(id)">{{ n.wait.label }}</button>} @else {<span class="mono">{{ n.wait.label }}</span>}}</span>
          <button type="button" class="btn" [disabled]="busy()" (click)="start()">Start now</button>
        </section>
      }
      @if (editing()) {
        <section class="edit">
          <h3 class="sec-title">Title</h3>
          <input class="edit-title" type="text" aria-label="Title" spellcheck="false" [value]="draftTitle()" (input)="draftTitle.set($any($event.target).value)" />
          <h3 class="sec-title">Description</h3>
          <textarea class="edit-desc" rows="6" aria-label="Description" spellcheck="false" [value]="draftDescription()" (input)="draftDescription.set($any($event.target).value)"></textarea>
          <h3 class="sec-title">Acceptance</h3>
          <textarea class="edit-acceptance" rows="4" aria-label="Acceptance" spellcheck="false" [value]="draftAcceptance()" (input)="draftAcceptance.set($any($event.target).value)"></textarea>
          <div class="actions">
            <button type="button" class="btn primary" [disabled]="!draftTitle().trim() || busy()" (click)="saveEdit()">Save</button>
            <button type="button" class="btn" [disabled]="busy()" (click)="cancelEdit()">Cancel</button>
          </div>
        </section>
      } @else {
        @if (ticket().description.trim()) {
          <section>
            <h3 class="sec-title">Description</h3>
            <div class="desc" [innerHTML]="html()"></div>
          </section>
        } @else if (isBacklog()) {
          <p class="desc-empty muted">No description yet.</p>
        }
        @if (ticket().acceptance.trim()) {
          <section>
            <h3 class="sec-title">Acceptance</h3>
            <div class="desc" [innerHTML]="acceptanceHtml()"></div>
          </section>
        }
      }
      @if (ticket().kind === 'epic') {
        <section class="subtasks">
          <h3 class="sec-title">Sub-tasks</h3>
          @if (subtasks().length) {
            <ul class="sub-list">
              @for (s of subtasks(); track s.id) {
                <li class="sub-row">
                  <span class="sub-id mono">{{ labelOf(s) }}</span>
                  <button type="button" class="link sub-title" (click)="openTicket.emit(s.id)">{{ s.title }}</button>
                  <span class="sub-state muted">{{ subState(s) }}</span>
                </li>
              }
            </ul>
          } @else {
            <div class="muted">None yet.</div>
          }
          @if (isBacklog()) {
            @if (adding()) {
              <div class="add-form">
                <input class="add-title" type="text" aria-label="Sub-task title" placeholder="Title" spellcheck="false" [value]="subTitle()" (input)="subTitle.set($any($event.target).value)" />
                <textarea class="add-desc" rows="3" aria-label="Sub-task description" placeholder="Description" spellcheck="false" [value]="subDesc()" (input)="subDesc.set($any($event.target).value)"></textarea>
                <textarea class="add-acc" rows="2" aria-label="Sub-task acceptance" placeholder="Acceptance" spellcheck="false" [value]="subAcc()" (input)="subAcc.set($any($event.target).value)"></textarea>
                <div class="actions">
                  <button type="button" class="btn primary" [disabled]="!subTitle().trim() || busy()" (click)="addSubtask()">Add</button>
                  <button type="button" class="btn" [disabled]="busy()" (click)="adding.set(false)">Cancel</button>
                </div>
              </div>
            } @else {
              <div class="actions"><button type="button" class="btn" (click)="adding.set(true)">Add sub-task</button></div>
            }
          }
        </section>
      }
      @if (ticket().screenshots?.length) {
        <section>
          <h3 class="sec-title">Screenshots</h3>
          <div class="shots" role="list" aria-label="Screenshots">
            @for (p of ticket().screenshots; track p) {
              <div class="shot" role="listitem" [title]="p">
                @if (previews()[p]; as src) { <img [src]="src" alt="Screenshot" /> }
              </div>
            }
          </div>
        </section>
      }
      @if (lastCheck(); as c) {
        <section>
          <details class="check">
            <summary>{{ summary(c) }} <span class="muted mono">{{ c.command }}</span></summary>
            <pre>{{ c.outputTail || '(no output)' }}</pre>
          </details>
        </section>
      }
      <section>
        <h3 class="sec-title">Activity</h3>
        @if (events().length) {
          <ol class="timeline">
            @for (e of events(); track e.id) {
              <li class="event">
                <span class="when mono">{{ time(e.ms) }}</span>
                <span class="what"><span class="label">{{ e.line.label }}</span>@if (e.line.detail) { <span class="detail"> {{ e.line.detail }}</span> }</span>
              </li>
            }
          </ol>
        } @else {
          <div class="muted">Nothing yet.</div>
        }
      </section>
            }
      @if (actionError(); as e) {
        <div class="error" role="alert">{{ e }}</div>
      }
    </div>
    <aside class="rail" aria-label="Details">
      <h2 class="rtitle">{{ ticket().title }}</h2>
      <div class="field"><span class="fk">Status</span><span class="fv" [class.wrap]="ticket().checks">@if (dot(); as d) { <span class="dot" [attr.data-status]="d" aria-hidden="true"></span> }{{ label() }}</span></div>
      <hmx-runs-on [workspaceId]="workspaceId()" [ticketId]="ticket().id" [ticket]="ticket()" />
      @if (ticket().agentId; as a) {
        <div class="field"><span class="fk">Agent</span><span class="fv"><button type="button" class="link" (click)="openTab.emit(a)">Open tab</button></span></div>
      }
      @if (ticket().branch; as b) {
        <div class="field"><span class="fk">Branch</span><span class="fv mono" [title]="b">{{ b }}</span></div>
      }
      @if (diffStat(); as d) {
        <div class="field"><span class="fk">Changes</span><span class="fv mono">{{ d[0] }} {{ d[0] === 1 ? 'file' : 'files' }} <span class="add">+{{ d[1] }}</span> <span class="del">−{{ d[2] }}</span></span></div>
      }
      @if (runTime(); as tm) {
        <div class="field"><span class="fk">Time</span><span class="fv mono">{{ tm }}</span></div>
      }
      @if (warnNoCheck()) {
        <div class="muted no-check">No check command: tests won't run automatically. Set one in board settings.</div>
      }
    </aside>
    </div>
    </div>
    @if (confirming(); as c) {
      <hmx-confirm-dialog [title]="(c === 'delete' ? 'Delete ' : 'Reset ') + labelOf(ticket()) + '?'" [body]="confirmBody(c)"
        [confirmLabel]="c === 'delete' ? 'Delete' : 'Reset'" [danger]="true" (confirmed)="confirmed(c)" (cancelled)="confirming.set(null)" />
    }
  `,
  styles: `
    ${DRAWER_STYLES}
    .edit input {
      width: 100%; box-sizing: border-box; padding: 6px 10px; color: var(--text); background: var(--pane-bg);
      border: 1px solid var(--field-border); border-radius: 6px; font: inherit;
    }
    .edit .sec-title:not(:first-child) { margin-top: 10px; }
    .waiting { display: flex; align-items: center; justify-content: space-between; gap: 8px; color: var(--text-2); }
    .waiting .names { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .waiting .btn { flex: none; }
    .part-of { margin: -8px 0 -8px; }
    .sub-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
    .sub-row { display: flex; align-items: baseline; gap: 8px; }
    .sub-id { flex: none; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .sub-title { min-width: 0; color: var(--text); text-align: left; overflow-wrap: anywhere; }
    .sub-state { margin-left: auto; flex: none; font-size: calc(11.5px * var(--text-scale, 1)); }
    .add-form { display: flex; flex-direction: column; gap: 6px; margin-top: 10px; }
    .add-form input {
      width: 100%; box-sizing: border-box; padding: 6px 10px; color: var(--text); background: var(--pane-bg);
      border: 1px solid var(--field-border); border-radius: 6px; font: inherit;
    }
    .link { padding: 0; border: 0; background: none; color: var(--accent); font: inherit; cursor: pointer; }
    .link:hover { text-decoration: underline; }
    .sub-row .link, .part-of .link { color: var(--text); }
    .blocked .q {
      margin: 0 0 14px; padding: 12px 14px; border: 1px solid var(--hairline); border-radius: 8px;
      background: var(--hover); color: var(--text); line-height: 1.6; white-space: pre-wrap; overflow-wrap: anywhere;
      max-height: 320px; overflow-y: auto; user-select: text;
    }
    .blocked textarea { margin-top: 2px; }
    .actions { display: flex; gap: 8px; margin-top: 10px; }
    .desc { color: var(--text-2); overflow-wrap: anywhere; }
    .desc :first-child { margin-top: 0; }
    .desc :last-child { margin-bottom: 0; }
    .timeline { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
    .event { display: flex; gap: 8px; align-items: baseline; }
    .when { flex: none; width: 5.5em; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .label { color: var(--text); }
    .detail { color: var(--text-2); overflow-wrap: anywhere; white-space: pre-wrap; }
    .shots { display: flex; flex-wrap: wrap; gap: 8px; }
    .shot { width: 120px; height: 80px; border: 1px solid var(--border); border-radius: 4px; overflow: hidden; background: var(--hover); }
    .shot img { display: block; width: 100%; height: 100%; object-fit: cover; }
  `,
})
export class TicketDrawerComponent {
  private readonly api = inject(HmuxApi);
  private readonly board = inject(BoardService);
  private readonly store = inject(WorkspaceStore);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly destroyRef = inject(DestroyRef);

  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();
  readonly closed = output<void>();
  /** Show this agent's tab (and close the board). */
  readonly openTab = output<string>();
  /** Select another ticket (the one this ticket starts after). */
  readonly openTicket = output<number>();
  /** The approved plan's steps (tickets from before plans have none). */
  protected readonly plan = computed(() => this.ticket().plan ?? []);
  /** An epic's steps as its sub-tasks built them: each sub-task keeps its own copy (status, notes, approved changes). */
  protected readonly livePlan = computed(() =>
    this.plan().map((s) => (s.sub === null ? s : (this.subtasks().find((t) => t.id === s.sub)?.plan ?? []).find((p) => p.n === s.n) ?? s)),
  );
  /** Reply and Approve change act on the agent's open question, so the card shows only while it is blocked on one. */
  protected readonly changeOpen = computed(() => this.ticket().state === 'blocked' && this.ticket().blockedKind === 'ask');
  /** An epic's sub-tasks, in order (from the board). */
  readonly subtasks = input<TicketDto[]>([]);
  /** A sub-task's epic. */
  readonly parent = input<TicketDto | null>(null);
  /** The board has no check command, so an epic's tests never run on their own. */
  readonly noCheckCommand = input(false);

  protected readonly detail = signal<TicketDetailDto | null>(null);
  /** Fresh from the details; the board's is the last one stored, and only for Review. */
  protected readonly diffStat = computed(() => {
    const d = this.detail()?.ticket;
    return (d?.id === this.ticket().id ? d.diffStat : null) ?? this.ticket().diffStat;
  });
  protected readonly tab = signal<'overview' | 'commits'>('overview');
  /** Wall clock for the checks' time; ticks only while the ticket has checks. */
  private readonly now = signal(Date.now());
  private readonly atChecks = computed(() => !!this.ticket().checks);
  private readonly clock = effect((onCleanup) => {
    if (!this.atChecks()) return;
    this.now.set(Date.now());
    const tick = setInterval(() => this.now.set(Date.now()), 1000);
    onCleanup(() => clearInterval(tick));
  });
  protected readonly label = computed(() => {
    const t = this.ticket();
    if (t.checks && t.state !== 'blocked') return `${reviewAndChecks(t) ?? checksLabel(t.checks)} · ${formatElapsed(this.now() - t.checks.sinceMs)}`;
    const both = reviewAndChecks(t);
    if (both) return both;
    if (t.checksQueued) return 'Waiting to run checks';
    // A merge blocked by the main checkout says so instead of just "In review".
    return t.state === 'review' && t.subStatus === 'waiting for main checkout' ? 'Waiting for main checkout' : stateLabel(t.state);
  });
  protected readonly dot = computed(() => {
    const d = ticketDot(this.ticket());
    return d === 'running' || d === 'needs_you' || d === 'limited' || d === 'checks' ? d : null;
  });
  protected readonly permission = signal<Extract<AcpTabState, { type: 'permission' }> | null>(null);
  protected readonly answeredLine = ANSWERED_LINE;
  /** Answered on a full board: it goes on when a slot frees, or now, over the limit. */
  protected readonly answeredWaiting = computed(() => this.ticket().state === 'in_progress' && waitsForSlot(this.ticket()));
  /** Set once Start now succeeded, so the waiting line goes before the board refreshes. */
  private readonly released = signal(false);
  protected readonly waitingFor = computed(() => {
    const t = this.ticket();
    if (!t.waiting || this.released()) return null;
    const open = waitsOf(t).filter((w) => !w.done);
    if (!open.length) return null;
    return {
      title: `Starts after ${joinNames(open.map((w) => w.label))}`,
      names: open.map((wait, i) => ({ wait, gap: nameGap(i, open.length) })),
    };
  });
  /** Rail's Time: how long it has run (from the run's start), or how long it took once Done. */
  protected readonly runTime = computed(() => {
    const t = this.ticket();
    if (t.state === 'done') return t.activeMs ? formatDuration(t.activeMs) : '';
    if (t.state !== 'in_progress' && t.state !== 'blocked') return '';
    return formatElapsed(Date.now() - (this.detail()?.run?.startedMs ?? t.createdMs));
  });
  protected readonly loadError = signal('');
  protected readonly actionError = signal('');
  protected readonly note = signal('');
  protected readonly busy = signal(false);
  protected readonly confirming = signal<'reset' | 'delete' | null>(null);
  protected readonly html = computed(() => renderMarkdown(this.ticket().description));
  protected readonly acceptanceHtml = computed(() => renderMarkdown(this.ticket().acceptance));
  protected readonly events = computed(() => (this.detail()?.events ?? []).map((e) => ({ ...e, line: eventLine(e) })));
  protected readonly lastCheck = computed(() => this.detail()?.checks.at(-1) ?? null);
  /** Any state, except while checks or a merge are in flight. */
  protected readonly canDelete = computed(() => !isBusy(this.ticket()));
  /** Deleting will tear down an agent, worktree and branch. */
  protected readonly hasRun = computed(() => !['backlog', 'done'].includes(this.ticket().state));
  protected readonly summary = checkSummary;
  /** Only Backlog tickets can be edited or started from here. */
  protected readonly isBacklog = computed(() => this.ticket().state === 'backlog');
  protected readonly labelOf = ticketLabel;
  /** An epic cannot start until the owner has added at least one sub-task. */
  protected readonly warnNoCheck = computed(() => this.noCheckCommand() && this.ticket().kind === 'epic' && ['backlog', 'in_progress'].includes(this.ticket().state));
  protected readonly noSubtasks = computed(() => this.ticket().kind === 'epic' && !(this.ticket().subtaskIds?.length || this.subtasks().length));
  protected readonly adding = signal(false);
  protected readonly subTitle = signal('');
  protected readonly subDesc = signal('');
  protected readonly subAcc = signal('');
  protected readonly editing = signal(false);
  protected readonly draftTitle = signal('');
  protected readonly draftDescription = signal('');
  protected readonly draftAcceptance = signal('');
  /** Screenshot thumbnails (data URLs) by path. */
  protected readonly previews = signal<Record<string, string>>({});
  private seq = 0;
  private alive = true;
  private deciding = false;

  constructor() {
    afterNextRender(() => {
      this.host.nativeElement.focus();
    });
    this.destroyRef.onDestroy(() => (this.alive = false));
    // Reload on any change of the board row (it moves whenever the backend does).
    effect(() => {
      const t = this.ticket();
      if (t.state !== 'backlog') untracked(() => this.editing.set(false));
      void this.load(t);
    });
    effect(() => {
      const paths = this.ticket().screenshots ?? [];
      untracked(() => {
        for (const p of paths) {
          if (p in this.previews()) continue;
          this.api
            .imagePreview(p, { workspaceId: this.workspaceId() })
            .then((src) => this.previews.update((m) => ({ ...m, [p]: src })))
            .catch(() => {});
        }
      });
    });
  }

  protected time(ms: number): string {
    return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  }

  private async load(t: TicketDto): Promise<void> {
    const seq = ++this.seq;
    try {
      const d = await this.api.ticketDetail(this.workspaceId(), t.id);
      let perm: Extract<AcpTabState, { type: 'permission' }> | null = null;
      if (t.state === 'blocked' && t.blockedKind === 'permission' && t.agentId) {
        const s = await this.api.acpState(t.agentId).catch(() => null);
        if (s?.type === 'permission') perm = s;
      }
      if (!this.alive || seq !== this.seq) return;
      this.detail.set(d);
      this.permission.set(perm);
      this.loadError.set('');
    } catch (e) {
      if (this.alive && seq === this.seq) this.loadError.set(errText(e));
    }
  }

  protected onKey(e: KeyboardEvent): void {
    if (this.confirming()) return;
    // ⌘⌫ outside a text field deletes (after the confirm).
    const t = e.target as HTMLElement | null;
    if (e.metaKey && e.key === 'Backspace' && this.canDelete() && !(t && isTextField(t))) {
      e.preventDefault();
      this.confirming.set('delete');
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

  protected decide(requestId: string, optionId: string): void {
    const id = this.ticket().agentId;
    if (!id || this.deciding) return;
    this.deciding = true;
    this.actionError.set('');
    // Keep the options until the answer lands; a failure leaves them to retry.
    void this.api.acpPermission(id, requestId, optionId).then(
      () => this.permission.set(null),
      (e) => this.actionError.set(errText(e)),
    ).finally(() => (this.deciding = false));
  }

  /** The agent's proposed plan change is fine: it edits the plan and carries on. */
  protected approveChange(): Promise<boolean> {
    return this.act(() => this.api.ticketPlanChangeApprove(this.workspaceId(), this.ticket().id));
  }

  /** Reply on the plan-change card: answer in the Needs you field instead. */
  protected focusAnswer(): void {
    this.host.nativeElement.querySelector<HTMLTextAreaElement>('textarea.answer')?.focus();
  }

  /** The open question: one line from the board, with detail, file and approval once the ticket's events load. */
  protected readonly ask = computed(() => {
    const t = this.ticket();
    const ev = [...(this.detail()?.events ?? [])].reverse().find((e) => e.kind === 'ask');
    const p = (ev?.payload ?? {}) as { question?: string; detail?: string | null; file?: string | null; approval?: boolean; options?: AskOptionDto[]; must_ask_label?: string | null };
    return { question: t.blockedDetail || p.question || '', detail: p.detail ?? null, file: p.file ?? null, approval: !!p.approval, options: p.options ?? [], mustAsk: p.must_ask_label ?? null };
  });

  protected sendAnswer(text: string): Promise<boolean> {
    return this.act(() => this.api.ticketAnswer(this.workspaceId(), this.ticket().id, text));
  }

  protected openFile(): Promise<boolean> {
    const file = this.ask().file;
    return this.act(() => (file ? this.api.ticketOpenFile(this.workspaceId(), this.ticket().id, file) : Promise.resolve()));
  }

  /** Carry on after a block; `withNote` sends the typed note to the agent. */
  protected resume(withNote: boolean): Promise<boolean> {
    const note = withNote ? this.note().trim() : '';
    return this.act(async () => {
      await this.api.ticketResume(this.workspaceId(), this.ticket().id, note || undefined);
      this.note.set('');
    });
  }

  protected subState(s: TicketDto): string {
    return s.subStatus && s.state === 'review' ? s.subStatus[0].toUpperCase() + s.subStatus.slice(1) : stateLabel(s.state);
  }

  protected async addSubtask(): Promise<void> {
    const title = this.subTitle().trim();
    if (!title) return;
    const ok = await this.act(() => this.api.ticketCreate(this.workspaceId(), title, this.subDesc(), this.subAcc(), [], false, 'task', this.ticket().id));
    if (ok) {
      this.subTitle.set('');
      this.subDesc.set('');
      this.subAcc.set('');
      this.adding.set(false);
    }
  }

  protected startEdit(): void {
    const t = this.ticket();
    this.draftTitle.set(t.title);
    this.draftDescription.set(t.description);
    this.draftAcceptance.set(t.acceptance);
    this.actionError.set('');
    this.editing.set(true);
  }

  protected cancelEdit(): void {
    this.editing.set(false);
  }

  protected async saveEdit(): Promise<void> {
    const title = this.draftTitle().trim();
    if (!title) return;
    const ok = await this.act(() =>
      this.api.ticketUpdate(this.workspaceId(), this.ticket().id, {
        title,
        description: this.draftDescription(),
        acceptance: this.draftAcceptance(),
      }),
    );
    if (ok) this.editing.set(false);
  }

  /** As in Review: the owner starts a waiting ticket now, over the limit. */
  protected startNow(): Promise<boolean> {
    return this.act(() => this.api.ticketStart(this.workspaceId(), this.ticket().id));
  }

  /** Move to In Progress; the backend also clears "proposed". */
  protected async start(): Promise<void> {
    let queued: string | null = null;
    const ok = await this.act(async () => {
      queued = await this.api.ticketStart(this.workspaceId(), this.ticket().id);
    });
    if (ok) this.released.set(true);
    // The board is full: say so instead of looking like nothing happened.
    if (ok && queued) this.actionError.set(queued);
  }

  /** A draft joins the queue; the backend clears "proposed". */
  protected ready(): Promise<boolean> {
    return this.act(() => this.api.ticketReady(this.workspaceId(), this.ticket().id));
  }

  protected confirmBody(c: 'reset' | 'delete'): string {
    if (c === 'reset') return 'Stops its agent and puts it back in Backlog.';
    return this.hasRun() ? 'Stops its agent and deletes its worktree and branch, including any commits.' : "This can't be undone.";
  }

  /** The owner confirmed in the dialog: it closes now; a failure shows in the ticket. */
  protected confirmed(c: 'reset' | 'delete'): void {
    this.confirming.set(null);
    void (c === 'delete' ? this.remove() : this.reset());
  }

  protected reset(): Promise<boolean> {
    return this.act(() => this.api.ticketReset(this.workspaceId(), this.ticket().id));
  }

  protected remove(): Promise<boolean> {
    return this.act(async () => {
      await this.api.ticketDelete(this.workspaceId(), this.ticket().id);
      this.closed.emit();
    });
  }

  private async act(f: () => Promise<unknown>): Promise<boolean> {
    this.busy.set(true);
    this.actionError.set('');
    try {
      await f();
      this.confirming.set(null);
      return true;
    } catch (e) {
      this.actionError.set(errText(e));
      return false;
    } finally {
      this.busy.set(false);
    }
  }
}
