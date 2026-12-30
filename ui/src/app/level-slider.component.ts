import { ChangeDetectionStrategy, Component, ElementRef, input, output, signal, viewChild } from '@angular/core';

/**
 * A 0–10 scale drawn like `.hmx-seg`: the picked number sits in a pill that
 * slides. Drag it, click a number, or use the arrow keys. A hidden native
 * range input keeps the keyboard and screen readers. Styles: `.hmx-level`.
 */
@Component({
  selector: 'hmx-level-slider',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div #track class="hmx-level" [class.pointer]="byPointer()" [style.--n]="value()" (pointerdown)="down($event)" (pointermove)="drag($event)"
      (pointerup)="up()" (pointercancel)="up()">
      <i aria-hidden="true"></i>
      @for (l of levels; track l) {
        <span aria-hidden="true" [class.in]="l < value()" [class.at]="l === value()">{{ l }}</span>
      }
      <input #range type="range" min="0" [max]="top" step="1" [value]="value()" [attr.aria-label]="ariaLabel()"
        [attr.aria-valuetext]="valueText()" (keydown)="byPointer.set(false)" (blur)="byPointer.set(false)" (input)="picked.emit(+range.value)" />
    </div>
  `,
  styles: `:host { flex: none; }`,
})
export class LevelSliderComponent {
  readonly value = input.required<number>();
  readonly ariaLabel = input('');
  readonly valueText = input('');
  /** The level under the pointer while dragging: show it, don't save it. */
  readonly moved = output<number>();
  /** The level let go of, or stepped to by keyboard. */
  readonly picked = output<number>();

  protected readonly levels = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
  protected readonly top = this.levels.length - 1;
  private readonly track = viewChild.required<ElementRef<HTMLElement>>('track');
  private readonly range = viewChild.required<ElementRef<HTMLInputElement>>('range');
  /** Focused by the pointer: no focus ring until a key is pressed. */
  protected readonly byPointer = signal(false);
  /** The level of the drag under way. */
  private dragging: number | null = null;

  protected down(e: PointerEvent): void {
    if (e.button !== 0) return;
    e.preventDefault();
    this.byPointer.set(true);
    this.range().nativeElement.focus({ preventScroll: true });
    this.track().nativeElement.setPointerCapture?.(e.pointerId);
    this.to(e.clientX);
  }

  protected drag(e: PointerEvent): void {
    if (this.dragging !== null) this.to(e.clientX);
  }

  protected up(): void {
    if (this.dragging === null) return;
    this.picked.emit(this.dragging);
    this.dragging = null;
  }

  private to(x: number): void {
    const r = this.track().nativeElement.getBoundingClientRect();
    const n = Math.max(0, Math.min(this.top, Math.floor(((x - r.left) / r.width) * this.levels.length)));
    if (n === this.dragging) return;
    this.dragging = n;
    this.moved.emit(n);
  }
}
