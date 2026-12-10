import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { TicketDto } from '../api.service';
import { renderMarkdown } from '../markdown';
import { PlanStepsComponent } from './plan-steps.component';

/**
 * The ticket as it is being planned (frames 2-3 of the plan-first mock): title,
 * design, plan steps and Approve. Shared by the ⌘K planning dialog and the
 * quick look's planning panel; the host does the approving.
 */
@Component({
  selector: 'hmx-plan-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [PlanStepsComponent],
  template: `
    <div class="sc">
      <div>
        <div class="t-id mono">T-{{ ticket().id }} · Backlog · {{ ticket().kind ?? 'task' }}</div>
        @if (ticket().naming) { <div class="t-title naming" [title]="ticket().title">Naming…</div> } @else { <div class="t-title">{{ ticket().title }}</div> }
      </div>
      <div class="sec">
        <h5>Design @if (ticket().design) { <span class="ok">✓ agreed</span> } @if (ticket().mockPath) { <button type="button" class="hmx-plan-act" (click)="openMock.emit()">Open mock</button> }</h5>
        @if (ticket().design) { <div class="md" [innerHTML]="html()"></div> } @else { <div class="pending"></div><div class="pending s"></div> }
      </div>
      <div class="sec">
        <h5>{{ ticket().plan.length ? 'Plan · ' + ticket().plan.length + ' steps' : 'Plan' }}</h5>
        @if (ticket().plan.length) { <hmx-plan-steps [steps]="ticket().plan" [subtasks]="subtasks()" mode="review" /> } @else { <div class="pending s"></div> }
      </div>
    </div>
    <div class="foot">
      <span class="note" [attr.role]="queued() ? 'status' : null">{{ queued() || (plannerWorking() ? 'Claude is still working on the plan' : ticket().plan.length ? 'Starts T-' + ticket().id + ' with a fresh agent that follows these steps only' : "Approve unlocks once there's a plan") }}</span>
      @if (error(); as e) { <span class="note bad" role="alert">{{ e }}</span> }
      <button type="button" class="hmx-plan-act approve" [class.primary]="ticket().plan.length > 0" [disabled]="!ticket().plan.length || busy() || !!queued() || plannerWorking()" (click)="approve.emit()">Approve <kbd>⌘↵</kbd></button>
    </div>
  `,
  styles: `
    :host { min-height: 0; display: flex; flex-direction: column; }
    kbd { font: 11.5px var(--font-mono); padding: 1px 6px; border: 1px solid var(--border); border-radius: 6px; color: var(--text-2); background: var(--surface); }
    .sc { flex: 1; min-height: 0; overflow-y: auto; padding: 18px 20px; display: flex; flex-direction: column; gap: 16px; }
    .t-id { font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .t-title.naming { color: var(--text-3); }
    .t-title { font-size: calc(19px * var(--text-scale, 1)); font-weight: 600; line-height: 1.3; margin-top: 2px; }
    .sec h5 { margin: 0 0 6px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); display: flex; align-items: center; gap: 8px; }
    .sec h5 .ok { color: var(--st-done); font-size: calc(11px * var(--text-scale, 1)); }
    .md { color: var(--text-2); font-size: calc(13.5px * var(--text-scale, 1)); }
    .md :first-child { margin-top: 0; }
    .md :last-child { margin-bottom: 0; }
    .md code { font: 12.5px var(--font-mono); padding: 0 4px; border-radius: 6px; background: var(--surface); }
    .pending { height: 10px; border-radius: 6px; background: var(--hover-strong); margin-top: 8px; }
    .pending.s { width: 60%; }
    .foot { flex: none; display: flex; align-items: center; gap: 10px; padding: 12px 20px; border-top: 1px solid var(--hairline); }
    .note { flex: 1; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .note.bad { color: var(--danger); }
    .approve { display: inline-flex; align-items: center; gap: 8px; }
    .approve:disabled { opacity: 0.5; }
    .approve.primary kbd { background: transparent; border-color: color-mix(in srgb, var(--primary-fg) 25%, transparent); color: var(--primary-fg); }
  `,
})
export class PlanCardComponent {
  readonly ticket = input.required<TicketDto>();
  readonly openMock = output<void>();
  readonly subtasks = input<TicketDto[]>([]);
  readonly busy = input(false);
  /** Approve's queue message (e.g. waiting for a slot): shown, not an error. */
  readonly queued = input('');
  /** The planner is mid-reply, so the plan may still change: Approve waits. */
  readonly plannerWorking = input(false);
  readonly error = input('');
  readonly approve = output<void>();
  protected readonly html = computed(() => renderMarkdown(this.ticket().design));
}
