import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { AgentDto } from './api.service';
import { ctxLevel } from './ctx';
import { GaugeRingComponent } from './gauge-ring.component';

/**
 * Pane-footer readout of how much of the agent's context window is used:
 * a ring, "6%" and "Context" (the same pill as the Claude chat footer), amber
 * from 70%, red from 90%. Read-only: the pill look of its neighbours (the
 * model and effort pickers) without their hover or focus.
 */
@Component({
  selector: 'hmx-ctx-meter',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GaugeRingComponent],
  template: `
    <span
      class="hmx-pill ctx"
      [class.warn]="level() === 'warn'"
      [class.danger]="level() === 'danger'"
      [attr.title]="label()"
      [attr.aria-label]="label()"
    >
      <hmx-gauge-ring [pct]="pct()" />
      <span class="pct">{{ pct() }}%</span>
      <span class="label">Context</span>
    </span>
  `,
  styles: `
    :host { display: flex; flex: none; align-items: center; }
    .ctx { gap: 6px; --lvl: var(--text); }
    /* Not interactive: no hover border like the pickers' pills. */
    .ctx:hover { border-color: var(--border); }
    .ctx.warn { --lvl: var(--st-needs-you); }
    .ctx.danger { --lvl: var(--danger); }
    .pct { color: var(--text); font-variant-numeric: tabular-nums; }
    .ctx.warn .pct, .ctx.danger .pct { color: var(--lvl); }
    .label { color: var(--text-3); }
  `,
})
export class CtxMeterComponent {
  readonly agent = input.required<AgentDto>();
  protected readonly pct = computed(() => Math.round(this.agent().contextPct ?? 0));
  protected readonly level = computed(() => ctxLevel(this.pct()));
  protected readonly label = computed(() => `Context window: ${this.pct()}% used`);
}
