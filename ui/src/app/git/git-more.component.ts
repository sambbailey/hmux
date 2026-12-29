import { ChangeDetectionStrategy, Component, ElementRef, inject, input, output } from '@angular/core';
import { SimMenu } from '../sim/sim-menu';

/** The ⋯ of a narrow Git bar: Undo, Redo and Branch, which there is no room for. */
@Component({
  selector: 'hmx-git-more',
  changeDetection: ChangeDetectionStrategy.OnPush,
  // The simulator menus' rows and popover (styles.css).
  host: { class: 'hmx-sim-menu' },
  template: `
    <button #btn type="button" class="ib" aria-label="More Git actions" title="More Git actions" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="toggle()">
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><circle cx="2.5" cy="7" r="1.15" fill="currentColor"/><circle cx="7" cy="7" r="1.15" fill="currentColor"/><circle cx="11.5" cy="7" r="1.15" fill="currentColor"/></svg>
    </button>
    @if (open()) {
      <div #pop class="hmx-pop end" role="menu" aria-label="More Git actions" (keydown)="onKey($event)">
        <button type="button" role="menuitem" class="mi" [disabled]="!canUndo()" [title]="undoTitle()" (click)="close(true); undo.emit()">↶ Undo</button>
        <button type="button" role="menuitem" class="mi" [disabled]="!canRedo()" [title]="redoTitle()" (click)="close(true); redo.emit()">↷ Redo</button>
        <div class="sep" role="separator"></div>
        <button type="button" role="menuitem" class="mi" [disabled]="busy()" title="New branch from HEAD" (click)="close(); branch.emit(anchor)">New branch…</button>
      </div>
    }
  `,
})
export class GitMoreComponent extends SimMenu {
  readonly canUndo = input(false);
  readonly undoTitle = input('');
  readonly canRedo = input(false);
  readonly redoTitle = input('');
  readonly busy = input(false);
  readonly undo = output<void>();
  readonly redo = output<void>();
  /** Where to put the new branch card. */
  readonly branch = output<HTMLElement>();

  protected readonly anchor = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
}
