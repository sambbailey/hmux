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
  untracked,
  viewChild,
} from '@angular/core';
import type { AgentDto } from './api.service';
import { EFFORTS, EffortSwitcher } from './effort';
import { HELD_HINT, canHoldPick, canSwitchModel } from './model';
import { PICKER_STYLES } from './picker-styles';

/** Gap between the pill and the panel above it. */
const GAP = 6;

/**
 * Pane-footer effort switcher, built like the model picker beside it: a pill
 * ("High ⌃") opening a panel upward with the five levels, ✓ on the level the
 * statusline reports. Picking types `/effort <level>` into the agent's pane,
 * only while it is idle or done. No search field: ↑/↓ move, Enter picks,
 * Esc or a click outside closes.
 */
@Component({
  selector: 'hmx-effort-picker',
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
      class="hmx-pill effort-btn"
      [class.pending]="shown().pending"
      [class.open]="open()"
      aria-haspopup="listbox"
      [attr.aria-expanded]="open()"
      [attr.aria-label]="'Effort: ' + shown().label + '. Change effort'"
      (click)="toggle()"
    >
      <span class="name">{{ shown().label }}</span>
      <svg class="chev" width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
        <path d="M1.5 5l2.5-2.5L6.5 5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    @if (open()) {
      <div class="hmx-pop up panel" [style.bottom.px]="pos().bottom" [style.right.px]="pos().right">
        @if (busy()) {
          <div class="busy hmx-pop-muted" role="note">{{ busyHint }}</div>
        }
        <div
          #list
          class="list"
          role="listbox"
          aria-label="Effort"
          tabindex="-1"
          [attr.aria-activedescendant]="'hmx-effort-' + efforts[active()].value"
          (keydown)="onKey($event)"
        >
          @for (e of efforts; track e.value; let i = $index) {
            <button
              type="button"
              role="option"
              tabindex="-1"
              class="row"
              [id]="'hmx-effort-' + e.value"
              [attr.data-value]="e.value"
              [class.active]="i === active()"
              [attr.aria-selected]="e.value === current()"
              [disabled]="stopped()"
              (pointermove)="active.set(i)"
              (click)="pick(e.value)"
            >
              <span class="label">{{ e.label }}</span>
              <span class="check" aria-hidden="true">{{ e.value === current() ? '✓' : '' }}</span>
            </button>
          }
        </div>
      </div>
    }
  `,
  styles: [
    PICKER_STYLES,
    `
    .effort-btn { gap: 6px; }
    .effort-btn.pending .name { opacity: 0.55; }
    /* Five short rows: narrower than the model list. */
    .panel { width: 188px; }
  `,
  ],
})
export class EffortPickerComponent {
  readonly agent = input.required<AgentDto>();
  /** A level was picked: the app hands the keyboard back to the terminal. */
  readonly picked = output<void>();

  private readonly switcher = inject(EffortSwitcher);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild.required<ElementRef<HTMLButtonElement>>('btn');
  private readonly listEl = viewChild<ElementRef<HTMLElement>>('list');

  protected readonly efforts = EFFORTS;
  protected readonly busyHint = HELD_HINT;
  readonly open = signal(false);
  readonly active = signal(0);
  /** Distance from the window's bottom/right edges: the panel grows upward from the pill. */
  readonly pos = signal({ bottom: 0, right: 0 });
  /** Mid-task: picks are held, not sent. */
  readonly busy = computed(() => canHoldPick(this.agent()));
  /** Process gone: nothing can be picked. */
  readonly stopped = computed(() => !canSwitchModel(this.agent()) && !canHoldPick(this.agent()));
  readonly shown = computed(() => {
    this.switcher.pending();
    return this.switcher.display(this.agent());
  });
  /** The level the ✓ is on: always the one the statusline reports, never a pending pick. */
  readonly current = computed(() => this.agent().effort ?? '');

  constructor() {
    // The list takes the keyboard when the panel opens (there is no search field).
    afterRenderEffect(() => this.listEl()?.nativeElement.focus());
    // A pick the statusline has answered is over.
    effect(() => this.switcher.settle(this.agent()));
    // A pick made mid-task goes out once the agent is back at its prompt.
    effect(() => {
      const a = this.agent();
      this.switcher.held();
      untracked(() => void this.switcher.flush(a).catch((e) => console.warn('effort switch failed', e)));
    });
  }

  toggle(): void {
    if (this.open()) {
      this.close();
      return;
    }
    const r = this.btn().nativeElement.getBoundingClientRect();
    this.pos.set({ bottom: Math.round(window.innerHeight - r.top + GAP), right: Math.round(window.innerWidth - r.right) });
    // Start on the current level, so the highlight and the ✓ agree.
    this.active.set(Math.max(0, EFFORTS.findIndex((e) => e.value === this.current())));
    this.open.set(true);
  }

  close(): void {
    this.open.set(false);
  }

  onKey(e: KeyboardEvent): void {
    const n = EFFORTS.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      this.active.update((i) => (i + (e.key === 'ArrowDown' ? 1 : n - 1)) % n);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      void this.pick(EFFORTS[this.active()].value);
    }
  }

  onEscape(): void {
    if (!this.open()) return;
    this.close();
    this.btn().nativeElement.focus();
  }

  async pick(level: string): Promise<void> {
    if (this.stopped()) return;
    this.close();
    this.picked.emit();
    if (this.switcher.hold(this.agent(), level)) return;
    try {
      await this.switcher.choose(this.agent(), level);
    } catch (e) {
      console.warn('effort switch failed', e);
    }
  }

  onDocPointer(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
