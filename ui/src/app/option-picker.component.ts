import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  afterRenderEffect,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { PICKER_STYLES } from './picker-styles';

export interface OptionChoice {
  value: string;
  name: string;
  /** A quieter word on the right: what the choice takes, its size. */
  detail?: string;
}

/** Gap between the pill and the panel above it. */
const GAP = 6;

/**
 * A generic footer picker over a list of `{ value, name }` choices: the same
 * pill and upward panel as the terminal model/effort pickers (PICKER_STYLES),
 * with the same keyboard behaviour — ↑/↓ move (wrapping), Enter picks, Esc or
 * a click outside closes. It does no switching itself: it emits `pick`.
 * While `disabled` it is dimmed, does not open, and shows `disabledHint` as
 * its title. `pending` dims the shown name (a pick awaiting confirmation).
 */
@Component({
  selector: 'hmx-option-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(document:pointerdown)': 'onDocPointer($event)',
    '(document:keydown.escape)': 'onEscape()',
    '(window:resize)': 'close()',
  },
  template: `
    <button
      #btn
      type="button"
      class="hmx-pill opt-btn"
      [class.pending]="pending()"
      [class.open]="open()"
      [class.flash]="flashing()"
      [disabled]="disabled()"
      [attr.title]="disabled() ? disabledHint() : keyHint() ? label() + ' (' + keyHint() + ')' : null"
      (animationend)="flashing.set(false)"
      aria-haspopup="listbox"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="label() + ': ' + shownName() + '. Change ' + label().toLowerCase()"
      (click)="toggle()"
    >
      <span class="name">{{ shownName() }}</span>
      <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
        <path d="M1.5 5l2.5-2.5L6.5 5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    @if (open()) {
      <div class="hmx-pop up panel" [class.wide]="wide()" [style.bottom.px]="pos().bottom" [style.left.px]="pos().left">
        @if (keyHint()) {
          <div class="head" aria-hidden="true">
            <span class="head-label">{{ label() }}</span>
            <kbd class="mono">{{ keyHint() }}</kbd>
          </div>
        }
        <div
          #list
          class="list"
          role="listbox"
          [attr.aria-label]="label()"
          tabindex="-1"
          [attr.aria-activedescendant]="'hmx-opt-' + label() + '-' + choices()[active()]?.value"
          (keydown)="onKey($event)"
        >
          @for (c of choices(); track c.value; let i = $index) {
            <button
              type="button"
              role="option"
              tabindex="-1"
              class="row"
              [id]="'hmx-opt-' + label() + '-' + c.value"
              [attr.data-value]="c.value"
              [class.active]="i === active()"
              [attr.aria-selected]="c.value === current()"
              (pointermove)="active.set(i)"
              (click)="choose(c.value)"
            >
              <span class="label">{{ c.name }}</span>
              @if (c.detail) { <span class="detail">{{ c.detail }}</span> }
              <span class="check" aria-hidden="true">{{ c.value === current() ? '✓' : '' }}</span>
            </button>
          }
        </div>
        @if (action()) {
          <button type="button" class="action" (click)="close(); actionPick.emit()">{{ action() }}</button>
        }
      </div>
    }
  `,
  styles: [
    PICKER_STYLES,
    `
    /* In a narrow pane the pill shrinks and its name ellipsises instead of spilling out. */
    :host { flex: 0 1 auto; min-width: 0; }
    .opt-btn { gap: 6px; min-width: 0; max-width: 100%; }
    .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .chev { flex: none; }
    .opt-btn.pending .name { opacity: 0.55; }
    .opt-btn:disabled { opacity: 0.55; cursor: default; }
    .panel { width: 188px; }
    .panel.wide { width: 320px; }
    .detail { flex: none; margin-left: auto; color: var(--text-3); font-size: calc(11px * var(--text-scale, 1)); }
    .action { flex: none; padding: 8px 14px; border: 0; border-top: 1px solid var(--hairline); background: none; color: var(--text-2); font: inherit; text-align: left; cursor: pointer; }
    .action:hover { background: var(--row-active); color: var(--text); }
    /* The pill's shortcut, learned each time the picker opens. */
    .head {
      flex: none; display: flex; align-items: center; justify-content: space-between; gap: 8px;
      padding: 8px 14px 6px; border-bottom: 1px solid var(--hairline);
      font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3);
    }
    .head kbd { font-size: calc(11px * var(--text-scale, 1)); }
  `,
  ],
})
export class OptionPickerComponent {
  /** A row under the choices that does something else. */
  readonly action = input('');
  readonly actionPick = output<void>();
  /** Room for a detail beside each name. */
  readonly wide = input(false);
  /** The panel opened: a list that changes outside hmux can be read again. */
  readonly opened = output<void>();
  /** "Model" / "Effort": names the pill and the list for assistive tech. */
  readonly label = input.required<string>();
  readonly choices = input<OptionChoice[]>([]);
  /** The value the ✓ is on. */
  readonly current = input('');
  /** Shown when `current` is not among the choices (e.g. before they arrive). */
  readonly fallbackName = input('Default');
  readonly disabled = input(false);
  readonly disabledHint = input('');
  /** The shown name is a pick not yet confirmed. */
  readonly pending = input(false);
  /** The keyboard shortcut for this picker, named in the pill's title (e.g. `⌥P`). */
  readonly keyHint = input('');
  /** Bumped when a keyboard shortcut changed the value: the pill flashes once per change. */
  readonly flash = input(0);
  protected readonly flashing = signal(false);
  readonly pick = output<string>();

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');
  private readonly listEl = viewChild<ElementRef<HTMLElement>>('list');

  readonly open = signal(false);
  readonly active = signal(0);
  /** Distance from the window's bottom / left edges: the panel grows upward from the pill. */
  readonly pos = signal({ bottom: 0, left: 0 });
  protected readonly shownName = computed(() => this.choices().find((c) => c.value === this.current())?.name ?? this.fallbackName());

  constructor() {
    effect(() => {
      if (this.flash()) this.flashing.set(true);
    });
    // The list takes the keyboard when the panel opens.
    afterRenderEffect(() => this.listEl()?.nativeElement.focus());
  }

  toggle(): void {
    if (this.open()) {
      this.close();
      return;
    }
    if (this.disabled()) return;
    const r = this.btn().nativeElement.getBoundingClientRect();
    this.pos.set({ bottom: Math.round(window.innerHeight - r.top + GAP), left: Math.round(r.left) });
    this.active.set(Math.max(0, this.choices().findIndex((c) => c.value === this.current())));
    this.open.set(true);
    this.opened.emit();
  }

  close(): void {
    this.open.set(false);
  }

  onKey(e: KeyboardEvent): void {
    const n = this.choices().length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (n) this.active.update((i) => (i + (e.key === 'ArrowDown' ? 1 : n - 1)) % n);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const c = this.choices()[this.active()];
      if (c) this.choose(c.value);
    }
  }

  onEscape(): void {
    if (!this.open()) return;
    this.close();
    this.btn().nativeElement.focus();
  }

  choose(value: string): void {
    this.close();
    this.pick.emit(value);
  }

  onDocPointer(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
