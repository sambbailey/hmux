import { ChangeDetectionStrategy, Component, computed, inject, input, signal } from '@angular/core';
import { BoardConfirmCardComponent } from './board-confirm-card.component';
import { BoardConfirmService } from './board-confirm.service';
import { AboutYouService } from '../about-you.service';
import { RuleCardComponent } from '../rule-card.component';

/**
 * What a terminal Claude Code tab's Claude is asking: board actions waiting for
 * Allow/Deny, then suggested rules. The cards float over the bottom right of
 * its terminal, oldest first. Nothing renders (and clicks pass through) while
 * there are none.
 */
@Component({
  selector: 'hmx-board-confirm-stack',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [BoardConfirmCardComponent, RuleCardComponent],
  template: `
    @if (confirms().length || rules().length) {
      <div class="stack" role="region" aria-label="Claude's requests">
        @for (c of confirms(); track c.id) {
          <hmx-board-confirm-card [confirm]="c" [error]="errors()[c.id] ?? null" (decide)="decide(c.id, $event)" />
        }
        @for (r of rules(); track r.id) {
          <hmx-rule-card [suggestion]="r" [error]="ruleErrors()[r.id] ?? null" (decide)="decideRule(r.id, $event)" />
        }
      </div>
    }
  `,
  styles: `
    :host { position: absolute; right: 16px; bottom: 12px; z-index: 6; width: min(440px, calc(100% - 32px)); pointer-events: none; }
    .stack {
      display: flex; flex-direction: column; max-height: 70vh; overflow: auto; pointer-events: auto;
      border-radius: 8px; box-shadow: 0 8px 28px color-mix(in srgb, var(--shade) 45%, transparent);
    }
  `,
})
export class BoardConfirmStackComponent {
  readonly agentId = input.required<string>();
  private readonly svc = inject(BoardConfirmService);
  protected readonly confirms = computed(() => this.svc.forAgent(this.agentId())());
  /** Why answering a confirm failed, by confirm id. */
  protected readonly errors = signal<Record<number, string>>({});

  private readonly about = inject(AboutYouService);
  protected readonly rules = computed(() => this.about.forAgent(this.agentId())());
  /** Why answering a rule card failed, by suggestion id. */
  protected readonly ruleErrors = signal<Record<number, string>>({});

  protected decideRule(id: number, d: { everywhere: boolean; text: string }): void {
    this.ruleErrors.update(({ [id]: _, ...rest }) => rest);
    this.about.answer(id, d.everywhere, d.text).catch((e: unknown) => {
      this.ruleErrors.update((all) => ({ ...all, [id]: typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not answer.' }));
    });
  }

  protected decide(id: number, allow: boolean): void {
    this.errors.update(({ [id]: _, ...rest }) => rest);
    this.svc.respond(id, allow).catch((e: unknown) => {
      this.errors.update((all) => ({ ...all, [id]: typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not answer.' }));
    });
  }
}
