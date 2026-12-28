import { ChangeDetectionStrategy, Component, computed, input, linkedSignal, output } from '@angular/core';
import { RuleSuggestionDto } from './api.service';

/**
 * An agent suggests a rule about the owner: use it everywhere, or just here.
 * Built like the board confirm card. It never takes focus by itself. All text
 * is interpolated or bound, never HTML.
 */
@Component({
  selector: 'hmx-rule-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="q" role="group" aria-label="Remember this about you?" (keydown)="onKey($event)">
      <div class="q-head">
        <svg class="q-icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5h8v11l-4-3-4 3z" /></svg>
        <span class="q-head-title">Remember this about you?</span>
        <span class="q-status">From this chat</span>
      </div>
      <div class="q-body">
        <input #field type="text" class="rule" aria-label="Rule" maxlength="200" [value]="draft()" (input)="draft.set(field.value)" />
        @if (error()) {
          <div class="err" role="alert">{{ error() }}</div>
        }
      </div>
      <div class="q-actions">
        <button type="button" class="act quiet" (click)="send(false)">Just here</button>
        <button type="button" class="act" [disabled]="blank()" (click)="send(true)">Use everywhere</button>
      </div>
    </div>
  `,
  styles: `
    :host { display: block; width: 100%; box-sizing: border-box; margin-bottom: 8px; }
    .q {
      display: flex; flex-direction: column; border-radius: 8px; overflow: hidden;
      background: var(--pop-bg); border: 1px solid var(--field-border); animation: fade-in 160ms var(--ease);
    }
    .q-head {
      display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 0 12px;
      background: var(--surface); border-bottom: 1px solid var(--hairline);
    }
    .q-icon { flex: none; width: 13px; height: 13px; fill: none; stroke: var(--text-3); stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
    .q-head-title { color: var(--text); font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; }
    .q-status { margin-left: auto; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .q-body { padding: 10px 12px; }
    .rule {
      width: 100%; box-sizing: border-box; padding: 6px 8px; border: 1px solid transparent; border-radius: 6px;
      background: transparent; color: var(--text); font: inherit; outline: none;
    }
    .rule:hover { border-color: var(--border); }
    .rule:focus { background: var(--input-bg); border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    .err { margin-top: 8px; color: var(--st-stopped); font-size: calc(11.5px * var(--text-scale, 1)); }
    .q-actions { display: flex; justify-content: flex-end; gap: 2px; padding: 4px 6px; border-top: 1px solid var(--hairline); }
    .act {
      min-height: 24px; padding: 0 8px; border: none; border-radius: 5px; background: transparent; color: var(--text);
      font: inherit; font-size: calc(12px * var(--text-scale, 1)); cursor: default;
    }
    .act.quiet { color: var(--text-2); }
    .act:hover:not(:disabled) { background: var(--hover); }
    .act:disabled { opacity: .45; }
    .act:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .q { animation: none; } }
  `,
})
export class RuleCardComponent {
  readonly suggestion = input.required<RuleSuggestionDto>();
  /** Why the last answer did not go through, if it failed. */
  readonly error = input<string | null>(null);
  readonly decide = output<{ everywhere: boolean; text: string }>();

  // A computed first, so a refetched suggestion with the same text keeps the edit.
  private readonly original = computed(() => this.suggestion().text);
  protected readonly draft = linkedSignal(() => this.original());
  protected readonly blank = computed(() => !this.draft().trim());

  protected send(everywhere: boolean): void {
    this.decide.emit({ everywhere, text: this.draft() });
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.isComposing) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.draft.set(this.original());
    } else if (e.key === 'Enter' && (e.target as HTMLElement).tagName === 'INPUT') {
      e.preventDefault();
      if (!this.blank()) this.send(true);
    }
  }
}
