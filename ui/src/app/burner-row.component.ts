import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { Burner, fold, RAIL_MAX, ROW_MAX } from './burners';

/** A lead's working subagents as small dots, one each, under its name in the sidebar. */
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
        @if (folded().more; as n) {
          <span class="more mono">+{{ n }}</span>
        }
      </button>
    }
  `,
  styles: `
    :host { display: block; min-width: 0; }
    button {
      display: flex; flex-wrap: wrap; align-items: center; gap: 4px; width: 100%; min-height: 9px; padding: 0;
      border: 0; border-radius: 3px; background: none; color: var(--text-3); font: inherit; cursor: default;
    }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    /* A quiet ring is a pixel wider than a dot: it may not push the rest along. */
    .b { flex: none; display: grid; place-items: center; width: 6px; height: 7px; }
    .more, .fin { flex: none; font-size: calc(10px * var(--text-scale, 1)); line-height: 9px; }
    .ok { color: var(--st-done); }
    :host(.rail) button { gap: 3px; width: 32px; }
    :host(.rail) .b { width: 4px; height: 4px; }
    :host(.rail) .hmx-heat { width: 4px; height: 4px; }
    :host(.rail) .hmx-heat:is([data-heat='quiet'], [data-heat='limited']) { width: 5px; height: 5px; border-width: 1px; }
  `,
})
export class BurnerRowComponent {
  readonly burners = input.required<Burner[]>();
  readonly rail = input(false);
  /** Finished subagents still listed; shown only when none works. */
  readonly finished = input(0);

  protected readonly folded = computed(() => fold(this.burners(), this.rail() ? RAIL_MAX : ROW_MAX));
  protected readonly label = computed(() => {
    const n = this.burners().length;
    const what = (k: number, kind = '') => `Show ${k} ${kind}agent${k === 1 ? '' : 's'}`;
    return n ? what(n) : what(this.finished(), 'finished ');
  });
}
