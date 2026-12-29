import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import type { WorkspaceDto } from './api.service';
import { initials, tileColour } from './rail';

/** A workspace's letters on its own colour; a house for Home. */
@Component({
  selector: 'hmx-workspace-tile',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'tile',
    'aria-hidden': 'true',
    '[class.home]': 'ws().isHome',
    '[attr.data-size]': 'size()',
    '[style.--tint]': 'tint()',
  },
  template: `
    @if (ws().isHome) {
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 11.5 12 4l9 7.5"/><path d="M5.5 10v9.5h13V10"/><path d="M10 19.5v-5h4v5"/></svg>
    } @else { {{ letters() }} }
  `,
  styles: `
    :host {
      flex: none; display: grid; place-items: center; width: 18px; height: 18px; border-radius: 5px;
      background: color-mix(in srgb, var(--tint) 13%, var(--sidebar-bg)); color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text));
      font-size: calc(9px * var(--text-scale, 1)); font-weight: 600;
    }
    :host([data-size='24']) { width: 24px; height: 24px; border-radius: 6px; font-size: calc(10.5px * var(--text-scale, 1)); }
    :host([data-size='26']) {
      width: 26px; height: 26px; border-radius: 7px; font-size: calc(11px * var(--text-scale, 1)); letter-spacing: 0.02em;
      box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tint) 18%, transparent);
    }
    svg { width: 55%; height: 55%; }
  `,
})
export class WorkspaceTileComponent {
  readonly ws = input.required<Pick<WorkspaceDto, 'id' | 'name' | 'isHome'>>();
  readonly size = input<18 | 24 | 26>(18);
  protected readonly letters = computed(() => initials(this.ws().name));
  protected readonly tint = computed(() => (this.ws().isHome ? 'var(--ident-home)' : tileColour(this.ws().id)));
}
