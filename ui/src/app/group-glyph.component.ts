import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { LayoutNode } from './api.service';
import { glyphCells } from './group-layout';

const W = 16;
const H = 12;
const PAD = 2;

/**
 * The shape of a split group, drawn small at the start of its tab pill: one
 * block per pane, the focused one filled.
 */
@Component({
  selector: 'hmx-group-glyph',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <svg [attr.width]="w" [attr.height]="h" [attr.viewBox]="'0 0 ' + w + ' ' + h" aria-hidden="true">
      <rect x="0.5" y="0.5" [attr.width]="w - 1" [attr.height]="h - 1" rx="2.5" class="frame" />
      @for (c of cells(); track c.agentId) {
        <rect [attr.x]="c.x" [attr.y]="c.y" [attr.width]="c.w" [attr.height]="c.h" rx="1" class="cell" [class.on]="c.agentId === focused()" />
      }
    </svg>
  `,
  styles: `
    :host { flex: none; display: grid; place-items: center; }
    .frame { fill: none; stroke: var(--text-3); }
    .cell { fill: var(--hover-strong); }
    .cell.on { fill: var(--text); }
  `,
})
export class GroupGlyphComponent {
  readonly tree = input.required<LayoutNode>();
  /** The pane that has focus, if this group is the one showing. */
  readonly focused = input<string | null>(null);

  protected readonly w = W;
  protected readonly h = H;
  protected readonly cells = computed(() =>
    glyphCells(this.tree(), W - PAD * 2, H - PAD * 2).map((c) => ({ ...c, x: c.x + PAD, y: c.y + PAD })),
  );
}
