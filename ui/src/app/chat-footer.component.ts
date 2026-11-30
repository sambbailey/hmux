import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, inject, input, output, signal } from '@angular/core';
import { AcpConfigOption, AgentDto, HmuxApi } from './api.service';
import { BUSY_HINT } from './model';
import { OptionPickerComponent } from './option-picker.component';
import { ctxLevel } from './ctx';
import { GaugeRingComponent } from './gauge-ring.component';

const NOT_STARTED_HINT = 'Starts with your first message';

/**
 * The row under a Claude (ACP) tab's message box: the Model, Effort and
 * Mode pickers on the left (the adapter's `model`, `thought_level` and
 * `mode` config options; a mode pick also becomes the mode new tabs start in), the context-window pill on the right, styled like the usage
 * meter's gauges. A pick shows dimmed until the config the adapter reports
 * confirms it; if it fails the pick is dropped and `failed` carries why.
 */
@Component({
  selector: 'hmx-chat-footer',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GaugeRingComponent, OptionPickerComponent],
  template: `
    <div class="left">
      @for (p of pickers(); track p.category) {
        <hmx-option-picker
          [label]="p.label"
          [choices]="p.opt?.options ?? []"
          [current]="p.current"
          [pending]="p.pending"
          [disabled]="p.disabled"
          [disabledHint]="p.hint"
          (pick)="choose(p.opt!, $event)"
        />
      }
    </div>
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
  /** The session config options the adapter reported (empty before it starts). */
  readonly config = input<AcpConfigOption[]>([]);
  /** The tab is mid-turn: config can't change now. */
  readonly busy = input(false);
  /** A pick the adapter refused, as a sentence for the pane's notice line. */
  readonly failed = output<string>();

  private readonly api = inject(HmuxApi);
  /** Picks awaiting confirmation: option id -> picked value. */
  private readonly picks = signal<Record<string, string>>({});

  constructor() {
    // The adapter refused a pick: drop the dimmed values and say why.
    const un = this.api.onAcpConfigError((e) => {
      if (e.agentId !== this.agent().id) return;
      const picked = this.config().filter((o) => o.id in this.picks());
      this.picks.set({});
      const what = picked.map((o) => o.name).join(' and ') || 'the setting';
      this.failed.emit(`Couldn't change ${what}: ${e.message}`);
    });
    inject(DestroyRef).onDestroy(() => void un.then((f) => f()));
    // Whatever the adapter reports next settles every pick.
    effect(() => {
      this.config();
      this.picks.set({});
    });
  }

  protected readonly pickers = computed(() => {
    const cfg = this.config();
    const picks = this.picks();
    const mk = (category: string, label: string, beforeStart = true) => {
      const opt = cfg.find((o) => o.category === category);
      if (cfg.length ? !opt : !beforeStart) return null;
      const pick = opt ? picks[opt.id] : undefined;
      const notStarted = cfg.length === 0;
      return {
        category,
        label,
        opt,
        current: pick ?? opt?.current ?? '',
        pending: pick !== undefined,
        disabled: notStarted || this.busy(),
        hint: notStarted ? NOT_STARTED_HINT : BUSY_HINT,
      };
    };
    // The permission mode has no sensible placeholder: it shows once the session reports it.
    return [mk('model', 'Model'), mk('thought_level', 'Effort'), mk('mode', 'Mode', false)].filter((p) => p !== null);
  });

  protected async choose(opt: AcpConfigOption, value: string): Promise<void> {
    if (value === opt.current) return;
    this.picks.update((p) => ({ ...p, [opt.id]: value }));
    try {
      await this.api.acpSetConfig(this.agent().id, opt.id, value);
    } catch (e) {
      this.picks.update(({ [opt.id]: _, ...rest }) => rest);
      this.failed.emit(`Couldn't change ${opt.name}: ${e instanceof Error ? e.message : String(e)}`);
    }
  }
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
