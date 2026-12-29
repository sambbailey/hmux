import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { Job, MateDot } from './job';
import { GRIDS, Look } from './looks';

/**
 * A teammate's pixel character in the colour of its job, with a status dot on its corner when given one, cut out
 * of the surface it sits on (`--icon-cut`). Decorative: the name beside it speaks.
 */
@Component({
  selector: 'hmx-mate-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { 'aria-hidden': 'true', '[attr.data-job]': 'job()', '[attr.data-look]': 'look()' },
  template: `
    <svg [attr.width]="size()" [attr.height]="size()" viewBox="0 0 10 10" shape-rendering="crispEdges">
      @for (r of runs(); track $index) {
        <rect [attr.x]="r.x" [attr.y]="r.y" [attr.width]="r.width" height="1"/>
      }
    </svg>
    @if (dot(); as d) {
      <span class="dot" [attr.data-dot]="d"></span>
    }
  `,
  styles: `
    :host { position: relative; flex: none; display: inline-grid; place-items: center; --hue: var(--text-2); }
    svg { display: block; fill: var(--hue); }
    :host([data-job='frontend']) { --hue: color-mix(in srgb, var(--job-frontend) var(--ident-strength), var(--text)); }
    :host([data-job='backend']) { --hue: color-mix(in srgb, var(--job-backend) var(--ident-strength), var(--text)); }
    :host([data-job='tests']) { --hue: color-mix(in srgb, var(--job-tests) var(--ident-strength), var(--text)); }
    :host([data-job='docs']) { --hue: color-mix(in srgb, var(--job-docs) var(--ident-strength), var(--text)); }
    :host([data-job='security']) { --hue: color-mix(in srgb, var(--job-security) var(--ident-strength), var(--text)); }
    :host([data-job='devops']) { --hue: color-mix(in srgb, var(--job-devops) var(--ident-strength), var(--text)); }
    :host([data-job='design']) { --hue: color-mix(in srgb, var(--job-design) var(--ident-strength), var(--text)); }
    :host([data-job='data']) { --hue: color-mix(in srgb, var(--job-data) var(--ident-strength), var(--text)); }
    .dot {
      position: absolute; right: -3px; bottom: -3px; width: 7px; height: 7px; border-radius: 50%;
      box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg));
    }
    .dot[data-dot='running'] { background: var(--st-running); animation: pulse 1.8s ease-in-out infinite; }
    .dot[data-dot='idle'] { background: var(--st-idle); }
    .dot[data-dot='needs_you'] { background: var(--st-needs-you); }
    .dot[data-dot='stopped'] { background: var(--st-stopped); }
    @keyframes pulse { 50% { opacity: 0.4; } }
    @media (prefers-reduced-motion: reduce) { .dot[data-dot='running'] { animation: none; } }
  `,
})
export class MateIconComponent {
  readonly job = input.required<Job>();
  readonly look = input.required<Look>();
  readonly size = input(20);
  readonly dot = input<MateDot | null>(null);

  protected readonly runs = computed(() =>
    GRIDS[this.look()].flatMap((row, y) => [...row.matchAll(/#+/g)].map((m) => ({ x: m.index, y, width: m[0].length }))),
  );
}
