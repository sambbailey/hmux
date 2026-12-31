import { ChangeDetectionStrategy, Component, computed, inject, input, linkedSignal } from '@angular/core';
import { HmuxApi, TicketDto } from '../api.service';
import { ClaudeModels, listedModel, modelByValue } from '../model';
import { SelectComponent } from '../select.component';

type Tier = 'base' | 'stronger';

/** A model id as the owner knows it (`Opus 5.5`), else the id itself. */
export function modelName(id: string): string {
  return (modelByValue(id) ?? listedModel(id))?.label ?? id;
}

/**
 * The model a ticket starts on, with why beside it: the planner's reason, or
 * that the owner picked. Nothing once there is no choice to make.
 */
@Component({
  selector: 'hmx-model-pick',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [SelectComponent],
  template: `
    @if (ticket().modelPick) {
      <div class="model">
        <hmx-select align="left" ariaLabel="Model this ticket starts on" [options]="options()" [value]="chosen()" (changed)="pick($any($event))" />
        <span class="why">{{ error() || why() }}</span>
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    .model { display: flex; align-items: flex-start; gap: 10px; margin-bottom: 8px; }
    :host(:last-child) .model { margin-bottom: 0; }
    .why { min-width: 0; padding-top: 5px; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere; }
  `,
})
export class ModelPickComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly ticket = input.required<TicketDto>();

  protected readonly options = computed(() => {
    const p = this.ticket().modelPick;
    return p ? [{ value: 'base', label: modelName(p.base) }, { value: 'stronger', label: modelName(p.stronger) }] : [];
  });
  private readonly saved = computed(() => `${this.ticket().id}:${this.ticket().modelPick?.tier ?? 'base'}`);
  /** Shows the new choice at once; follows the ticket again when it changes. */
  protected readonly chosen = linkedSignal<string, Tier>({ source: this.saved, computation: (s) => s.split(':')[1] as Tier });
  private readonly ticketId = computed(() => this.ticket().id);
  protected readonly error = linkedSignal({ source: this.ticketId, computation: () => '' });
  protected readonly why = computed(() => {
    const p = this.ticket().modelPick;
    if (p?.by === 'planner') return p.reason;
    return p?.by === 'owner' ? 'Picked by you. A new plan keeps it.' : 'No pick in this plan, so it starts on the base model.';
  });

  constructor() {
    void inject(ClaudeModels).refresh();
  }

  protected async pick(tier: Tier): Promise<void> {
    const before = this.chosen();
    if (tier === before) return;
    this.error.set('');
    this.chosen.set(tier);
    try {
      await this.api.ticketPickModel(this.workspaceId(), this.ticket().id, tier);
    } catch (e) {
      this.chosen.set(before);
      this.error.set(e instanceof Error ? e.message : String(e));
    }
  }
}
