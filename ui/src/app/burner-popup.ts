import { DestroyRef, Directive, effect, ElementRef, inject, Injectable, input, signal, untracked } from '@angular/core';

/** Rest on the burners this long to open their list. */
const OPEN_MS = 120;
/** Time to cross the gap to the list. */
const CLOSE_MS = 200;

export interface PopupSpot {
  leadId: string;
  /** The lead's tab: the list opens beside it (sidebar) or under it (title bar). */
  tab: HTMLElement;
  /** Opened from the keyboard: focus moves into the list. */
  keyboard: boolean;
}

/** Which lead's subagent list is open. The list itself is drawn by AppComponent, outside the scrolling strip. */
@Injectable({ providedIn: 'root' })
export class BurnerPopup {
  readonly shown = signal<PopupSpot | null>(null);
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** Open, or about to be. */
  private last: PopupSpot | null = null;

  constructor() {
    // While open it takes the next Esc (before the chat, where it stops Claude) and closes on a press elsewhere.
    effect((onCleanup) => {
      if (!this.shown()) return;
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape') return;
        e.preventDefault();
        e.stopImmediatePropagation();
        this.hide(true);
      };
      const outside = (t: Element) => !t.closest?.('hmx-burner-list') && !this.shown()?.tab.contains(t);
      const down = (e: Event) => {
        if (outside(e.target as Element)) this.hide();
      };
      // The keyboard moving on closes it. No target: the window lost focus, or the focused row was redrawn.
      const left = (e: FocusEvent) => {
        const to = e.relatedTarget as Element | null;
        if (to && !outside(e.target as Element) && outside(to)) this.hide();
      };
      document.addEventListener('keydown', key, true);
      document.addEventListener('pointerdown', down, true);
      document.addEventListener('focusout', left, true);
      onCleanup(() => {
        document.removeEventListener('keydown', key, true);
        document.removeEventListener('pointerdown', down, true);
        document.removeEventListener('focusout', left, true);
      });
    });
  }

  rest(spot: PopupSpot): void {
    clearTimeout(this.timer);
    this.last = spot;
    this.timer = setTimeout(() => this.shown.set(spot), OPEN_MS);
  }

  open(spot: PopupSpot): void {
    clearTimeout(this.timer);
    this.last = spot;
    this.shown.set(spot);
  }

  /** What opened it is gone, or has nothing to list any more. */
  forget(spot: PopupSpot | null): void {
    if (spot && this.last === spot) this.hide();
  }

  /** The pointer is on the list. */
  keep(): void {
    clearTimeout(this.timer);
  }

  leave(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.shown.set(null), CLOSE_MS);
  }

  /** `refocus`: hand the keyboard back to the burners if it was in the list. */
  hide(refocus = false): void {
    clearTimeout(this.timer);
    const spot = this.shown();
    this.shown.set(null);
    if (refocus && spot?.keyboard) {
      this.quiet = true;
      spot.tab.querySelector<HTMLElement>('hmx-burner-row button')?.focus();
      this.quiet = false;
    }
  }

  /** Focus is being handed back: that must not open the list again. */
  quiet = false;
}

/** On a lead's burners (or its number in the title bar): opens the list of its subagents. Null: nothing to list. */
@Directive({
  selector: '[hmxBurnerAnchor]',
  host: {
    '(pointerenter)': 'id() && popup.rest(spot())',
    '(pointerleave)': 'id() && popup.leave()',
    '(focusin)': 'id() && !popup.quiet && popup.open(spot())',
    '(click)': 'click($event)',
  },
})
export class BurnerAnchorDirective {
  readonly id = input.required<string | null>({ alias: 'hmxBurnerAnchor' });
  protected readonly popup = inject(BurnerPopup);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;

  /** The last one this opened. */
  private mine: PopupSpot | null = null;

  constructor() {
    effect(() => {
      if (!this.id()) untracked(() => this.popup.forget(this.mine));
    });
    inject(DestroyRef).onDestroy(() => this.popup.forget(this.mine));
  }

  protected spot(keyboard = false): PopupSpot {
    return (this.mine = { leadId: this.id()!, tab: this.el.closest<HTMLElement>('.tab') ?? this.el, keyboard });
  }

  /** A mouse click selects the tab, as anywhere else on it: resting already showed the list. Enter or Space opens it. */
  protected click(e: MouseEvent): void {
    if (!this.id() || !(e.target as Element).closest('button')) return;
    // A click with no pointer behind it is Enter or Space.
    if (e.detail !== 0) {
      this.popup.hide();
      return;
    }
    e.stopPropagation();
    this.popup.open(this.spot(true));
  }
}
