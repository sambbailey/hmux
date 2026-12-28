import { ChangeDetectionStrategy, Component, booleanAttribute, input } from '@angular/core';

/** A simulator's icon: a phone, or a tablet. Mock: `docs/design/simulator-pane-mock.html`. */
@Component({
  selector: 'hmx-sim-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[attr.data-kind]': "tablet() ? 'tablet' : 'phone'" },
  template: `
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      @if (tablet()) {
        <path d="M4 1.8h8A1.2 1.2 0 0 1 13.2 3v10a1.2 1.2 0 0 1-1.2 1.2H4A1.2 1.2 0 0 1 2.8 13V3A1.2 1.2 0 0 1 4 1.8zM7.2 12h1.6" />
      } @else {
        <path d="M5.5 1.5h5a1.5 1.5 0 0 1 1.5 1.5v10a1.5 1.5 0 0 1-1.5 1.5h-5A1.5 1.5 0 0 1 4 13V3a1.5 1.5 0 0 1 1.5-1.5zM7.2 12.2h1.6" />
      }
    </svg>
  `,
  styles: `
    :host { flex: none; display: grid; place-items: center; width: 14px; height: 14px; }
    svg { display: block; }
  `,
})
export class SimIconComponent {
  readonly tablet = input(false, { transform: booleanAttribute });
}
