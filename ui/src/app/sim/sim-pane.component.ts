import { ChangeDetectionStrategy, Component, effect, inject, input, output } from '@angular/core';
import { HmuxApi, SimTabDto } from '../api.service';
import { clearPaneFocus } from '../pane-focus';

/** A simulator beside the terminals and chats. */
@Component({
  selector: 'hmx-sim-pane',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(pointerdown)': 'focusCell.emit()', '(focusin)': 'focusCell.emit()' },
  template: '',
  styles: ':host { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; }',
})
export class SimPaneComponent {
  private readonly api = inject(HmuxApi);
  readonly tab = input.required<SimTabDto>();
  /** The cell that has focus. */
  readonly focused = input(false);
  readonly focusCell = output<void>();

  constructor() {
    // No agent is being looked at: one that finishes now still says so.
    effect(() => {
      if (this.focused()) clearPaneFocus(this.api);
    });
  }
}
