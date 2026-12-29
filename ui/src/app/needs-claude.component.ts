import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';

/** Stands in for something that runs on Claude while Claude isn't added. */
@Component({
  selector: 'hmx-needs-claude',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `<span>{{ what() }}</span><button type="button" class="hmx-gbtn" (click)="add.emit()">Add Claude</button>`,
  styles: `
    :host { display: flex; align-items: center; gap: 10px; min-width: 0; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    button { flex: none; }
  `,
})
export class NeedsClaudeComponent {
  readonly what = input.required<string>();
  /** Open Settings › Agents. */
  readonly add = output<void>();
}
