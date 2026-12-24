import { ChangeDetectionStrategy, Component, ElementRef, OnDestroy, afterNextRender, inject, input, output, viewChild } from '@angular/core';

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * Small shared confirm modal (Settings chrome: `.hmx-modal-backdrop`). Focus
 * starts on Cancel; Esc and a backdrop click cancel; Tab stays inside.
 */
@Component({
  selector: 'hmx-confirm-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'hmx-modal-backdrop',
    '(click)': 'onBackdrop($event)',
    '(keydown)': 'onKey($event)',
  },
  template: `
    <div #dialog class="hmx-modal dlg" role="alertdialog" aria-modal="true" aria-labelledby="hmx-cd-title" aria-describedby="hmx-cd-body" tabindex="-1">
      <h2 id="hmx-cd-title">{{ title() }}</h2>
      @if (body()) {
        <p id="hmx-cd-body" class="body">{{ body() }}</p>
      }
      @if (items().length) {
        <ul class="items">
          @for (it of items(); track it.label) {
            <li>
              <span class="mono">{{ it.label }}</span>
              @if (it.note) { <span class="note">{{ it.note }}</span> }
            </li>
          }
        </ul>
      }
      <div class="acts">
        <button #cancel type="button" class="btn" (click)="cancelled.emit()">{{ cancelLabel() }}</button>
        <button type="button" class="btn" [class.danger]="danger()" (click)="confirmed.emit()">{{ confirmLabel() }}</button>
      </div>
    </div>
  `,
  styles: [
    `
    :host { z-index: 110; }
    .dlg { width: min(420px, 100%); height: auto; max-height: min(520px, 100%); padding: 18px 20px; gap: 10px; overflow: auto; }
    h2 { margin: 0; font-size: calc(14px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .body { margin: 0; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .items { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 4px; overflow: auto; font-size: calc(12.5px * var(--text-scale, 1)); }
    .items li { display: flex; flex-direction: column; color: var(--text); overflow-wrap: anywhere; }
    .note { color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .acts { display: flex; justify-content: flex-end; gap: 8px; margin-top: 6px; }
    .btn { min-height: 28px; padding: 0 12px; border: 1px solid var(--hairline); border-radius: 6px; background: transparent; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .btn:hover { background: var(--hover); color: var(--text); }
    .btn.danger { border-color: color-mix(in srgb, var(--danger) 50%, transparent); color: var(--danger); }
    .btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    `,
  ],
})
export class ConfirmDialogComponent implements OnDestroy {
  readonly title = input.required<string>();
  readonly body = input('');
  readonly items = input<{ label: string; note?: string }[]>([]);
  readonly confirmLabel = input('Confirm');
  readonly cancelLabel = input('Cancel');
  readonly danger = input(false);
  readonly confirmed = output<void>();
  readonly cancelled = output<void>();

  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly cancelBtn = viewChild.required<ElementRef<HTMLButtonElement>>('cancel');
  private readonly dialog = viewChild.required<ElementRef<HTMLElement>>('dialog');
  private readonly opener = document.activeElement as HTMLElement | null;

  constructor() {
    afterNextRender(() => this.cancelBtn().nativeElement.focus({ preventScroll: true }));
  }

  ngOnDestroy(): void {
    // Hand focus back to whatever opened the dialog.
    if (this.opener?.isConnected) this.opener.focus({ preventScroll: true });
  }

  protected onBackdrop(e: MouseEvent): void {
    if (e.target === this.el.nativeElement) this.cancelled.emit();
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.cancelled.emit();
      return;
    }
    if (e.key !== 'Tab') return;
    const items = Array.from(this.dialog().nativeElement.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (!items.length) return;
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (e.shiftKey && (active === first || active === this.dialog().nativeElement)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }
}
