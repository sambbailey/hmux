import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { AgentDto } from './api.service';
import { ctxLevel } from './ctx';

/**
 * Pane-footer readout of how much of the agent's context window is used:
 * "ctx 6%", amber from 70%, red from 90%. Read-only: the pill look of its
 * neighbours (the model and effort pickers) without their hover or focus.
 */
@Component({
  selector: 'hmx-ctx-meter',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span
      class="hmx-pill ctx"
      [class.warn]="level() === 'warn'"
      [class.danger]="level() === 'danger'"
      [attr.title]="label()"
      [attr.aria-label]="label()"
      >ctx {{ pct() }}%</span
    >
  `,
  styles: `
    :host { display: flex; flex: none; align-items: center; }
    .ctx { gap: 0; }
    /* Not interactive: no hover border like the pickers' pills. */
    .ctx:hover { border-color: var(--border); }
    .ctx.warn { color: var(--st-needs-you); }
    .ctx.danger { color: var(--danger); }
  `,
})
export class CtxMeterComponent {
  readonly agent = input.required<AgentDto>();
  protected readonly pct = computed(() => Math.round(this.agent().contextPct ?? 0));
  protected readonly level = computed(() => ctxLevel(this.pct()));
  protected readonly label = computed(() => `Context window: ${this.pct()}% used`);
}
