import { ChangeDetectionStrategy, Component, ElementRef, effect, inject, input, output, signal, viewChild } from '@angular/core';

/** The ⋯ in a Backlog ticket's bar: what isn't Start. */
@Component({
  selector: 'hmx-ticket-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onOutside($event)' },
  template: `
    <button #btn type="button" class="hmx-ib" aria-label="More" title="More" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="open.set(!open())">
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><circle cx="2.5" cy="7" r="1.15" fill="currentColor"/><circle cx="7" cy="7" r="1.15" fill="currentColor"/><circle cx="11.5" cy="7" r="1.15" fill="currentColor"/></svg>
    </button>
    @if (open()) {
      <div #pop class="hmx-pop pop" role="menu" aria-label="Ticket actions" (keydown)="onKey($event)">
        @if (canQueue()) { <button type="button" role="menuitem" (click)="close(true); queue.emit()">Queue for later</button> }
        <button type="button" role="menuitem" class="danger" (click)="close(true); remove.emit()">Delete ticket</button>
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; }
    .pop { position: absolute; top: calc(100% + 4px); right: 0; min-width: 168px; padding: 4px; display: flex; flex-direction: column; }
    .pop button { height: 28px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; text-align: left; white-space: nowrap; cursor: default; }
    .pop button:is(:hover, :focus-visible) { background: var(--row-active); color: var(--text); outline: none; }
    .pop button.danger { color: var(--danger); }
  `,
})
export class TicketMenuComponent {
  /** A parked draft with no plan can wait in the queue. */
  readonly canQueue = input(false);
  readonly queue = output<void>();
  readonly remove = output<void>();

  protected readonly open = signal(false);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');
  private readonly pop = viewChild<ElementRef<HTMLElement>>('pop');

  constructor() {
    effect(() => this.pop()?.nativeElement.querySelector('button')?.focus({ preventScroll: true }));
  }

  protected close(refocus: boolean): void {
    this.open.set(false);
    if (refocus) this.btn().nativeElement.focus({ preventScroll: true });
  }

  protected onOutside(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close(false);
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.close(true);
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const rows = [...this.pop()!.nativeElement.querySelectorAll('button')];
      rows[(rows.indexOf(document.activeElement as HTMLButtonElement) + (e.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length].focus({ preventScroll: true });
    }
  }
}
