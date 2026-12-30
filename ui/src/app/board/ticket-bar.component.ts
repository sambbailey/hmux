import { ChangeDetectionStrategy, ChangeDetectorRef, Component, ElementRef, afterRenderEffect, inject, input, output, signal, viewChild } from '@angular/core';

/**
 * A ticket tab's top bar, the Git view's bar for tickets (ticket-topbar mock
 * A): status dot, T-n, title, state word, the state's actions (projected,
 * `.hmx-gbtn`), then close. One bar for every ticket state.
 *
 * Actions marked `barMore` sit in the row while the bar is wide and behind a ⋯
 * when it is narrow: the same buttons either way, moved by CSS. `data-keep-open`
 * content leaves the ⋯ open when clicked.
 */
@Component({
  selector: 'hmx-ticket-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onOutside($event)' },
  template: `
    <div class="bar">
      @if (dot(); as d) { <span class="dot" [attr.data-status]="d" aria-hidden="true"></span> }
      @if (label()) { <span class="tid mono">{{ label() }}</span> }
      @if (title()) { <span class="tt" [title]="title()">{{ title() }}</span> }
      @if (state()) { <span class="st">{{ title() ? '· ' : '' }}{{ state() }}</span> }
      <span class="sp"></span>
      <span class="acts">
        <span class="more" (keydown)="onKey($event)">
          <button #btn type="button" class="hmx-ib" aria-label="More actions" title="More actions" [attr.aria-expanded]="open()" (click)="toggle()">
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><circle cx="2.5" cy="7" r="1.15" fill="currentColor"/><circle cx="7" cy="7" r="1.15" fill="currentColor"/><circle cx="11.5" cy="7" r="1.15" fill="currentColor"/></svg>
          </button>
          <span #items class="items" role="group" aria-label="More actions" [class.open]="open()" [class.hmx-pop]="open()" (click)="onPick($event)"><ng-content select="[barMore]" /></span>
        </span>
        <ng-content />
      </span>
      <button type="button" class="x" aria-label="Close ticket" title="Close (Esc)" (click)="closed.emit()">
        <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M3 3l6 6M9 3l-6 6"/></svg>
      </button>
    </div>
  `,
  styles: `
    :host { flex: none; display: block; min-width: 0; position: relative; z-index: 20; container: ticketbar / inline-size; }
    .bar { display: flex; align-items: center; gap: 8px; box-sizing: border-box; min-height: 44px; padding: 7px 12px 7px 16px; border-bottom: 1px solid var(--hairline); }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-idle); }
    .dot[data-status='running'] { background: var(--st-running); }
    .dot[data-status='needs_you'] { background: var(--st-needs-you); }
    .dot[data-status='done'] { background: var(--st-done); }
    .dot[data-status='limited'] { box-sizing: border-box; width: 7px; height: 7px; background: transparent; border: 1.5px solid var(--text-3); }
    .dot[data-status='checks'] { background: var(--st-running); animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .dot[data-status='checks'] { animation: none; } }
    .tid { flex: none; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .tt { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; font-size: calc(13px * var(--text-scale, 1)); color: var(--text); }
    .st { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); white-space: nowrap; }
    .sp { flex: 1 0 0; }
    .acts { position: relative; flex: none; min-width: 0; display: flex; align-items: center; justify-content: flex-end; gap: 8px; }
    .more, .items { display: contents; }
    .more > .hmx-ib { display: none; }
    .x { flex: none; display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); cursor: default; }
    .x:hover { background: var(--hover); color: var(--text); }
    .x:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @container ticketbar (max-width: 860px) {
      .acts { flex-wrap: wrap; }
      .more { display: block; }
      .more:has(> .items:empty) { display: none; }
      .more > .hmx-ib { display: grid; }
      .more > .hmx-ib[aria-expanded='true'] { background: var(--hover-strong); color: var(--text); }
      .items { display: none; }
      .items.open { display: flex; flex-direction: column; position: absolute; top: 32px; right: max(0px, 100% - 200px); width: 200px; padding: 4px; }
    }
    @container ticketbar (max-width: 720px) {
      .tt, .tt + .st { display: none; }
      /* No title to give way now: the actions shrink, and wrap when they don't fit. */
      .acts { flex: 0 1 auto; }
      .st { flex: 0 99 auto; }
    }
  `,
})
export class TicketBarComponent {
  /** `T-90` (empty: not a ticket yet), or `T-90.1` for a sub-task. */
  readonly label = input.required<string>();
  /** Empty when the page itself shows the title. */
  readonly title = input('');
  /** The state in words (Done, In progress, Draft…); empty hides it. */
  readonly state = input('');
  /** A status token name (running, needs_you, done, idle), or `limited` (hollow) or `checks` (pulsing); null hides the dot. */
  readonly dot = input<string | null>(null);
  readonly closed = output<void>();

  protected readonly open = signal(false);
  private readonly cdr = inject(ChangeDetectorRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');
  private readonly items = viewChild.required<ElementRef<HTMLElement>>('items');

  constructor() {
    afterRenderEffect(() => {
      if (this.open()) this.rows()[0]?.focus({ preventScroll: true });
    });
  }

  private rows(): HTMLButtonElement[] {
    return [...this.items().nativeElement.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
  }

  protected toggle(): void {
    this.open.set(!this.open());
  }

  protected close(refocus: boolean): void {
    this.open.set(false);
    if (refocus) this.btn().nativeElement.focus({ preventScroll: true });
  }

  protected onPick(e: Event): void {
    const t = e.target as Element;
    if (this.open() && t.closest('button') && !t.closest('[data-keep-open]')) this.close(true);
  }

  protected onKey(e: KeyboardEvent): void {
    if (!this.open()) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.close(true);
    } else if (e.key === 'Tab') {
      // Hide the list before the browser moves focus, so Tab goes on from the ⋯ and not into a button about to disappear.
      this.close(true);
      this.cdr.detectChanges();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const rows = this.rows();
      const at = rows.indexOf(document.activeElement as HTMLButtonElement);
      rows[Math.max(0, Math.min(rows.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1)))]?.focus({ preventScroll: true });
    }
  }

  protected onOutside(e: Event): void {
    if (this.open() && !this.btn().nativeElement.parentElement!.contains(e.target as Node)) this.close(false);
  }
}
