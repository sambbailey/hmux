import { Directive, ElementRef, inject, OnDestroy } from '@angular/core';

/**
 * Says on a scrolling list which way there is more: `more-above`, `more-below`.
 * The collapsed sidebars fade that edge (`.more-*` in styles.css), so an icon
 * cut to its tip does not look like a stray mark.
 */
@Directive({ selector: '[hmxScrollEdges]', host: { '(scroll)': 'update()' } })
export class ScrollEdgesDirective implements OnDestroy {
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  /** The list's own height, and its rows': either one changes what is out of sight. */
  private readonly sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => this.update());
  private readonly rows = new MutationObserver(() => this.watch());

  constructor() {
    this.rows.observe(this.el, { childList: true });
    this.watch();
  }

  /** Observing an element reports its size once, which also brings the edges up to date. */
  private watch(): void {
    this.sizes?.disconnect();
    for (const e of [this.el, ...this.el.children]) this.sizes?.observe(e);
  }

  protected update(): void {
    const { scrollTop, scrollHeight, clientHeight, classList } = this.el;
    classList.toggle('more-above', scrollTop > 1);
    classList.toggle('more-below', scrollTop + clientHeight < scrollHeight - 1);
  }

  ngOnDestroy(): void {
    this.sizes?.disconnect();
    this.rows.disconnect();
  }
}
