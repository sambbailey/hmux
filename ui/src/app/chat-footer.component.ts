import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { AgentDto } from './api.service';
import { ctxLevel } from './ctx';
import { GaugeRingComponent } from './gauge-ring.component';

/**
 * The row under a Claude (ACP) tab's message box: the context-window pill,
 * right-aligned and styled like the usage meter's gauges. The left slot is
 * for the model and effort pickers.
 */
@Component({
  selector: 'hmx-chat-footer',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GaugeRingComponent],
  template: `
    <div class="left"><ng-content /></div>
    @if (pct() !== null) {
      <span class="hmx-pill ctx" [attr.data-level]="level()" [attr.title]="label()" [attr.aria-label]="label()">
        <hmx-gauge-ring [pct]="pct()!" />
        <span class="pct">{{ pct() }}%</span>
        <span class="label">Context</span>
      </span>
    }
  `,
  styles: `
    :host { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-width: 0; margin-top: 6px; }
    .left { display: flex; align-items: center; gap: 8px; min-width: 0; }
    .ctx { margin-left: auto; gap: 6px; }
    /* Not interactive: no hover border. */
    .ctx:hover { border-color: var(--border); }
    .ctx { --lvl: #ededef; }
    .ctx[data-level='warn'] { --lvl: #f5a524; }
    .ctx[data-level='crit'] { --lvl: #ef6a6f; }
    .pct { color: var(--text); font-variant-numeric: tabular-nums; }
    .ctx[data-level='warn'] .pct, .ctx[data-level='crit'] .pct { color: var(--lvl); }
    .label { color: var(--text-3); }
  `,
})
export class ChatFooterComponent {
  readonly agent = input.required<AgentDto>();
  /** Whole percent, or null until the first usage is reported. */
  protected readonly pct = computed(() => {
    const a = this.agent();
    const p = a.contextPct;
    return a.kind === 'acp' && typeof p === 'number' && Number.isFinite(p) ? Math.round(p) : null;
  });
  protected readonly level = computed(() => {
    const l = ctxLevel(this.pct() ?? 0);
    return l === 'danger' ? 'crit' : l;
  });
  protected readonly label = computed(() => `Context window: ${this.pct()}% used`);
}
