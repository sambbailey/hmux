import { afterRenderEffect, ChangeDetectionStrategy, Component, ElementRef, inject, input, signal } from '@angular/core';

/** Kept clear of the tab and of the window's edges. */
const GAP = 8;

export interface RailLabel {
  tab: HTMLElement;
  name: string;
  state: string;
  stopped: boolean;
  /** Its shortcut and who opened it. */
  hint: string;
}

/** The hovered or focused tab's name on the collapsed sidebar. Drawn by AppComponent, outside the scrolling list. */
@Component({
  selector: 'hmx-rail-label',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'hmx-pop',
    role: 'tooltip',
    '[style.left.px]': 'at().left',
    '[style.top.px]': 'at().top',
  },
  template: `
    <span class="nm">{{ label().name }}</span>
    @if (label().state) {
      <span class="state mono" [class.stopped]="label().stopped">{{ label().state }}</span>
    }
    @if (label().hint) {
      <span class="hint">{{ label().hint }}</span>
    }
  `,
  styles: `
    :host {
      position: fixed; display: flex; align-items: center; gap: 10px; height: 28px; max-width: min(480px, calc(100vw - 72px));
      padding: 0 10px; border-radius: 8px; white-space: nowrap; pointer-events: none;
    }
    .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .state, .hint { flex: none; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    /* "… is using it" carries an agent's name, which can be long. */
    .state { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .state.stopped { color: var(--st-stopped); }
  `,
})
export class RailLabelComponent {
  readonly label = input.required<RailLabel>();

  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  protected readonly at = signal({ left: 0, top: 0 }, { equal: (a, b) => a.left === b.left && a.top === b.top });

  constructor() {
    afterRenderEffect(() => {
      const t = this.label().tab.getBoundingClientRect();
      const h = this.el.offsetHeight;
      const top = t.top + (t.height - h) / 2;
      this.at.set({ left: t.right + GAP, top: Math.max(GAP, Math.min(top, window.innerHeight - h - GAP)) });
    });
  }
}
