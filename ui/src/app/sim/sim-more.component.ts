import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';
import { SimMenu } from './sim-menu';

export type SimAction = 'home' | 'screenshot' | 'rotate' | 'shutdown' | 'settings';

/** The ⋯ of a simulator's pane; in a narrow one it also has the buttons there is no room for. */
@Component({
  selector: 'hmx-sim-more',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-sim-menu' },
  template: `
    <button #btn type="button" class="ib" aria-label="More actions" title="More actions" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="toggle()">
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><circle cx="2.5" cy="7" r="1.15" fill="currentColor"/><circle cx="7" cy="7" r="1.15" fill="currentColor"/><circle cx="11.5" cy="7" r="1.15" fill="currentColor"/></svg>
    </button>
    @if (open()) {
      <div #pop class="hmx-pop end" role="menu" aria-label="Simulator actions" (keydown)="onKey($event)">
        @if (tools()) {
          <button type="button" role="menuitem" class="mi" [disabled]="!live()" (click)="act('home')">Home</button>
          <button type="button" role="menuitem" class="mi" [disabled]="!running()" (click)="act('screenshot')">Screenshot</button>
          <button type="button" role="menuitem" class="mi" [disabled]="!live()" (click)="act('rotate')">Rotate</button>
          <div class="sep" role="separator"></div>
        }
        <button type="button" role="menuitem" class="mi" [disabled]="!running()" (click)="act('shutdown')">Shut Down</button>
        <div class="sep" role="separator"></div>
        <button type="button" role="menuitem" class="mi" (click)="act('settings')">Simulator settings…</button>
      </div>
    }
  `,
})
export class SimMoreComponent extends SimMenu {
  /** Home, Screenshot and Rotate are in here. */
  readonly tools = input(false);
  /** A picture shows. */
  readonly live = input(false);
  readonly running = input(false);
  readonly pick = output<SimAction>();

  protected act(a: SimAction): void {
    this.close(true);
    this.pick.emit(a);
  }
}
