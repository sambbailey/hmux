import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { PlanStage } from '../api.service';

const STAGES = ['Talk', 'Design', 'Plan', 'Approve'] as const;
const STAGE_INDEX: Record<PlanStage, number> = { talk: 0, design: 1, plan: 2, approve: 3, approved: 3 };

/** The planning trail Talk › Design › Plan › Approve, up to the ticket's stage. */
@Component({
  selector: 'hmx-plan-stages',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'stages', role: 'group', 'aria-label': 'Planning stage' },
  template: `
    @for (s of stages; track s; let i = $index) {
      @if (i) { <i aria-hidden="true">›</i> }
      <span [class.done]="i < index()" [class.now]="i === index()">{{ s }}</span>
    }
  `,
  styles: `
    :host { display: flex; align-items: center; gap: 6px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    span { padding: 0 9px; line-height: 22px; border-radius: 14px; }
    .done { color: var(--text-2); }
    .now { background: var(--hover-strong); color: var(--text); }
    i { font-style: normal; color: var(--st-idle); }
  `,
})
export class PlanStagesComponent {
  readonly stage = input.required<PlanStage>();
  protected readonly stages = STAGES;
  protected readonly index = computed(() => STAGE_INDEX[this.stage()]);
}
