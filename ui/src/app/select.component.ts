import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';

export interface SelectOption {
  value: string;
  label: string;
}

/**
 * hmux's own dropdown (the native <select> popup ignores the theme): a
 * pill showing the chosen label that opens a themed panel below it, ✓ on
 * the current option. ↑/↓ + Enter pick, Esc closes, a click outside closes.
 *
 * Optional live preview (off unless bound): ↑/↓/Home/End emit `previewed` with
 * the highlighted value (hover never does); closing without a pick (Esc, Tab,
 * outside click, the trigger) emits `previewEnded`, a pick emits only `changed`.
 */
@Component({
  selector: 'hmx-select',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onDocPointer($event)', '[class.left]': "align() === 'left'" },
  template: `
    <button
      #trigger
      type="button"
      class="trigger"
      [class.open]="open()"
      aria-haspopup="listbox"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="ariaLabel()"
      [disabled]="disabled()"
      (click)="toggle()"
    >
      <span class="current">{{ shown() }}</span>
      <svg class="chev" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m7 10 5 5 5-5"></path></svg>
    </button>
    @if (open()) {
      <div
        #panel
        class="hmx-pop panel"
        role="listbox"
        tabindex="-1"
        [attr.aria-label]="ariaLabel()"
        [attr.aria-activedescendant]="id + '-' + active()"
        (keydown)="onKeydown($event)"
      >
        @for (o of options(); track o.value; let i = $index) {
          <div
            class="row"
            role="option"
            [id]="id + '-' + i"
            [class.active]="active() === i"
            [attr.aria-selected]="o.value === value()"
            (pointerenter)="active.set(i)"
            (click)="choose(o.value)"
          >
            <span class="label">{{ o.label }}</span>
            @if (o.value === value()) {
              <svg class="check" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5 10 17 19 7"></path></svg>
            }
          </div>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: inline-flex; flex: none; }
    button { font: inherit; color: inherit; cursor: default; }
    .trigger {
      display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 0 10px; box-sizing: border-box;
      font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text); background: var(--input-bg);
      border: 1px solid var(--field-border); border-radius: 6px;
      transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
    }
    .trigger:disabled { opacity: 0.5; }
    .trigger:hover:not(:disabled), .trigger.open { border-color: var(--focus-border); }
    .trigger:focus-visible { outline: none; border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    .chev { flex: none; color: var(--text-3); transition: transform 160ms var(--ease); }
    .trigger.open .chev { transform: rotate(180deg); }
    .panel {
      position: absolute; top: calc(100% + 4px); right: 0; min-width: 100%; width: max-content; max-width: 320px;
      max-height: 320px; overflow-y: auto; padding: 4px; outline: none;
    }
    :host(.left) .panel { left: 0; right: auto; }
    .row {
      display: flex; align-items: center; gap: 12px; min-height: 30px; padding: 0 10px; border-radius: 6px;
      color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1));
    }
    .row.active { background: var(--row-active); color: var(--text); }
    .label { flex: 1; white-space: nowrap; font-weight: 500; }
    .check { flex: none; color: var(--text-2); }
    @media (prefers-reduced-motion: reduce) { .chev { transition: none; } }
  `,
})
export class SelectComponent {
  readonly options = input.required<SelectOption[]>();
  readonly value = input<string>('');
  readonly ariaLabel = input<string>('');
  /** Which edge of the pill the panel lines up with. */
  readonly align = input<'left' | 'right'>('right');
  readonly disabled = input<boolean>(false);
  readonly changed = output<string>();
  /** The highlighted option moved by keyboard while open: its value (not committed). */
  readonly previewed = output<string>();
  /** The list closed without a pick after a preview: drop it. */
  readonly previewEnded = output<void>();
  private previewing = false;

  readonly open = signal(false);
  readonly active = signal(0);
  protected readonly id = `hmx-sel-${Math.random().toString(36).slice(2, 8)}`;

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  protected readonly shown = computed(() => {
    const opts = this.options();
    return (opts.find((o) => o.value === this.value()) ?? opts[0])?.label ?? '';
  });

  constructor() {
    afterRenderEffect(() => {
      this.panelRef()?.nativeElement.focus({ preventScroll: true });
    });
    afterRenderEffect(() => {
      const i = this.active();
      this.panelRef()?.nativeElement.querySelector(`#${this.id}-${i}`)?.scrollIntoView?.({ block: 'nearest' });
    });
  }

  toggle(): void {
    if (this.open()) this.close();
    else {
      this.active.set(Math.max(0, this.options().findIndex((o) => o.value === this.value())));
      this.open.set(true);
    }
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
    if (this.previewing) {
      this.previewing = false;
      this.previewEnded.emit();
    }
  }

  choose(value: string): void {
    this.previewing = false;
    this.close(true);
    this.changed.emit(value);
  }

  private preview(): void {
    this.previewing = true;
    this.previewed.emit(this.options()[this.active()].value);
  }

  protected onKeydown(e: KeyboardEvent): void {
    const n = this.options().length;
    switch (e.key) {
      case 'ArrowDown':
        this.active.update((i) => (i + 1) % n);
        this.preview();
        break;
      case 'ArrowUp':
        this.active.update((i) => (i - 1 + n) % n);
        this.preview();
        break;
      case 'Home':
        this.active.set(0);
        this.preview();
        break;
      case 'End':
        this.active.set(n - 1);
        this.preview();
        break;
      case 'Enter':
      case ' ':
        this.choose(this.options()[this.active()].value);
        break;
      case 'Escape':
        this.close(true);
        break;
      case 'Tab':
        this.close();
        return;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
