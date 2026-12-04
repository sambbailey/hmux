import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';

/** Ring geometry: 14px box, 2px stroke. */
const R = 6;
const CIRC = 2 * Math.PI * R;

/** `stroke-dasharray` of a ring filled to `pct` percent. */
export function ringDash(pct: number): string {
  const len = (CIRC * pct) / 100;
  return `${len.toFixed(2)} ${CIRC.toFixed(2)}`;
}

/**
 * The 14px gauge ring of the usage meter and the context pill: a track and
 * a fill arc. The fill takes its colour from the host's `--lvl`.
 */
@Component({
  selector: 'hmx-gauge-ring',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <svg class="ring" width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
      <circle class="track" cx="7" cy="7" r="${R}" />
      <circle class="fill" cx="7" cy="7" r="${R}" [attr.stroke-dasharray]="dash()" transform="rotate(-90 7 7)" />
    </svg>
  `,
  styles: `
    :host { display: flex; flex: none; }
    .ring { flex: none; display: block; }
    .track { fill: none; stroke: var(--divider); stroke-width: 2; }
    .fill { fill: none; stroke: var(--lvl); stroke-width: 2; stroke-linecap: round; transition: stroke-dasharray 300ms var(--ease); }
  `,
})
export class GaugeRingComponent {
  readonly pct = input.required<number>();
  protected readonly dash = computed(() => ringDash(this.pct()));
}
