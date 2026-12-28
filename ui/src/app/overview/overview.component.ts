import { ChangeDetectionStrategy, Component, signal } from '@angular/core';

/** Every workspace and its agents on one screen (docs/design/overview-mock.html). */
@Component({
  selector: 'hmx-overview',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="bar">
      <input #box type="text" class="find" aria-label="Filter agents and workspaces" placeholder="Filter…" autocomplete="off" spellcheck="false" [value]="text()" (input)="text.set(box.value)" (keydown.escape)="clear($event)" />
    </div>
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 22; display: flex; flex-direction: column; background: var(--pane-bg); outline: none; }
  `,
})
export class OverviewComponent {
  protected readonly text = signal('');

  /** With text in it the filter takes Esc; empty, Esc closes Overview. */
  protected clear(e: Event): void {
    if (!this.text()) return;
    e.preventDefault();
    this.text.set('');
  }
}
