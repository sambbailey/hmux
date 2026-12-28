import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { Burner, fold } from './burners';

/** A lead's working subagents as small dots: beside its timer in the sidebar, centred under its icon on the rail. */
@Component({
  selector: 'hmx-burner-row',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class.rail]': 'rail()' },
  template: `
    @if (burners().length || (finished() && !rail())) {
      <button type="button" [attr.aria-label]="label()">
        @for (b of folded().shown; track b.id) {
          <span class="b"><span class="hmx-heat" [attr.data-heat]="b.state"></span></span>
        } @empty {
          <span class="fin mono"><span class="ok">✓</span> {{ finished() }}</span>
        }
        @if (folded().count; as n) {
          <span class="n mono">{{ n }}</span>
        }
      </button>
    }
  `,
  styles: `
    :host { flex: none; display: block; }
    button {
      position: relative; display: flex; align-items: center; justify-content: center; gap: 4px; min-height: 20px; padding: 0;
      border: 0; border-radius: 3px; background: none; color: var(--text); font: inherit; cursor: default;
    }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    /* A quiet ring is a pixel wider than a dot: it may not push the rest along. */
    .b { flex: none; display: grid; place-items: center; width: 5px; height: 5px; }
    .hmx-heat { width: 5px; height: 5px; }
    .hmx-heat:is([data-heat='quiet'], [data-heat='limited']) { width: 6px; height: 6px; border-width: 1.2px; }
    .n, .fin { flex: none; font-size: calc(10px * var(--text-scale, 1)); line-height: 1; font-variant-numeric: tabular-nums; }
    .fin { color: var(--text-3); }
    .ok { color: var(--st-done); }
    /* As high as a dot, so the number adds no height; easier to hit than it looks. */
    :host(.rail) button { width: 32px; height: 5px; min-height: 0; }
    :host(.rail) button::after { content: ''; position: absolute; inset: -4px 0 -9px; }
  `,
})
export class BurnerRowComponent {
  readonly burners = input.required<Burner[]>();
  readonly rail = input(false);
  /** Finished subagents still listed; shown only when none works. */
  readonly finished = input(0);

  protected readonly folded = computed(() => fold(this.burners()));
  protected readonly label = computed(() => {
    const n = this.burners().length;
    const what = (k: number, kind = '') => `Show ${k} ${kind}agent${k === 1 ? '' : 's'}`;
    return n ? what(n) : what(this.finished(), 'finished ');
  });
}
