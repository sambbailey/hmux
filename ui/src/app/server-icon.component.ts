import { ChangeDetectionStrategy, Component, input } from '@angular/core';

/** A remote's mark: two stacked servers, a 1.4px stroke in a 16x16 box. Also Settings' Remotes entry. */
export const SERVER_ICON =
  'M3.2 2.75h9.6a1.2 1.2 0 0 1 1.2 1.2v1.85a1.2 1.2 0 0 1-1.2 1.2H3.2a1.2 1.2 0 0 1-1.2-1.2V3.95a1.2 1.2 0 0 1 1.2-1.2z' +
  'M3.2 9h9.6a1.2 1.2 0 0 1 1.2 1.2v1.85a1.2 1.2 0 0 1-1.2 1.2H3.2a1.2 1.2 0 0 1-1.2-1.2V10.2A1.2 1.2 0 0 1 3.2 9z' +
  'M4.5 4.9v.1M4.5 11.1v.1';

@Component({
  selector: 'hmx-server-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `<svg [attr.width]="size()" [attr.height]="size()" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path [attr.d]="d"/></svg>`,
  styles: `:host { flex: none; display: flex; color: var(--icon-dim); }`,
})
export class ServerIconComponent {
  readonly size = input(16);
  protected readonly d = SERVER_ICON;
}
