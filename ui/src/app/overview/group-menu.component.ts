import { ChangeDetectionStrategy, Component, input, output, signal } from '@angular/core';
import { SimMenu } from '../sim/sim-menu';

/** ⋯ on a workspace's heading in Overview's sidebar. */
@Component({
  selector: 'hmx-group-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-sim-menu' },
  template: `
    <button #btn type="button" class="ib" [attr.aria-label]="'More for ' + name()" title="More" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="show($event)">
      <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>
    </button>
    @if (open()) {
      <!-- Fixed: the list scrolls and would cut it off. -->
      <div #pop class="hmx-pop" role="menu" [attr.aria-label]="name()" style="position: fixed; width: 180px" [style.left.px]="at().x" [style.top.px]="at().y" (keydown)="onKey($event)">
        <button type="button" role="menuitem" class="mi" (click)="close(true); openWorkspace.emit()">Open workspace</button>
        <button type="button" role="menuitem" class="mi" [disabled]="!canClear()" (click)="close(true); clear.emit()">Clear completed</button>
      </div>
    }
  `,
})
export class GroupMenuComponent extends SimMenu {
  readonly name = input.required<string>();
  readonly canClear = input(false);
  readonly openWorkspace = output<void>();
  readonly clear = output<void>();
  protected readonly at = signal({ x: 0, y: 0 });

  protected show(e: Event): void {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    this.at.set({ x: r.left, y: Math.max(8, Math.min(r.bottom + 4, window.innerHeight - 76)) });
    this.toggle();
  }
}
