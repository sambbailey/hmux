import { ChangeDetectionStrategy, Component, input } from '@angular/core';
import { BRAND_ICONS } from './brand-icons';

/** The Claude logo in Claude's colour, in place of the old text glyph. */
@Component({
  selector: 'hmx-claude-mark',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `<svg [attr.width]="size()" [attr.height]="size()" viewBox="0 0 24 24" aria-hidden="true"><path [attr.d]="path" fill="currentColor"/></svg>`,
  styles: `
    :host { display: inline-flex; flex: none; color: var(--brand-claude); }
    svg { display: block; }
  `,
})
export class ClaudeMarkComponent {
  readonly size = input(14);
  protected readonly path = BRAND_ICONS.claude.path;
}
