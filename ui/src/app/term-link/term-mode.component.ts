import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';
import { SimMenu } from '../sim/sim-menu';

/** Drive or Guide: a word in a linked terminal's status line that opens the choice. */
@Component({
  selector: 'hmx-term-mode',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-sim-menu' },
  template: `
    <button #btn type="button" class="hmx-hold quiet" aria-haspopup="menu" [attr.aria-expanded]="open()" [title]="guide() ? 'Guide: you type, ' + name() + ' watches' : 'Drive: ' + name() + ' can type'" (click)="toggle()">
      {{ guide() ? 'Guide' : 'Drive' }}
      <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 6l4 4 4-4" /></svg>
    </button>
    @if (open()) {
      <div #pop class="hmx-pop end" role="menu" aria-label="Who types" (keydown)="onKey($event)">
        <button type="button" role="menuitem" class="mi" [class.on]="!guide()" [attr.aria-current]="!guide()" (click)="choose(false)">Drive<span class="v">{{ name() }} types</span></button>
        <button type="button" role="menuitem" class="mi" [class.on]="guide()" [attr.aria-current]="guide()" (click)="choose(true)">Guide<span class="v">You type</span></button>
      </div>
    }
  `,
  styles: `
    .hmx-pop.end { width: 220px; }
    .v { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  `,
})
export class TermModeComponent extends SimMenu {
  readonly guide = input.required<boolean>();
  /** The linked agent. */
  readonly name = input.required<string>();
  /** The other one was picked. */
  readonly changed = output<boolean>();

  protected choose(guide: boolean): void {
    this.close(true);
    if (guide !== this.guide()) this.changed.emit(guide);
  }
}
