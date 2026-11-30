import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, input, output, signal, untracked, inject } from '@angular/core';
import { PICKER_STYLES } from './picker-styles';

export interface MenuRow {
  id: string;
  label: string;
  description?: string;
  hint?: string;
  enabled: boolean;
  mono?: boolean;
}

export interface MenuSection {
  heading?: string;
  rows: MenuRow[];
  /** Plain non-clickable line under the heading (e.g. the account line). */
  note?: string;
}

/**
 * Popover list of rows in sections, shared by the `/` command menu and the
 * `⋯` actions menu. The parent may forward keys through `move()` /
 * `pickActive()` (textarea keeps focus), or the menu handles its own keys
 * when focused. No wrap; disabled rows are skipped.
 */
@Component({
  selector: 'hmx-command-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div
      class="hmx-pop panel"
      role="listbox"
      [id]="listId()"
      tabindex="-1"
      [attr.aria-label]="ariaLabel()"
      [attr.aria-activedescendant]="activeDomId()"
      (keydown)="onKey($event)"
    >
      @for (s of sections(); track $index) {
        <div class="section">
          @if (s.heading) {
            <div class="heading">{{ s.heading }}</div>
          }
          @if (s.note) {
            <div class="note">{{ s.note }}</div>
          }
          @for (r of s.rows; track r.id) {
            <button
              type="button"
              role="option"
              tabindex="-1"
              class="row"
              [id]="'hmx-cmd-' + r.id"
              [attr.data-id]="r.id"
              [class.active]="r.id === activeId()"
              [attr.aria-selected]="r.id === activeId()"
              [attr.aria-disabled]="!r.enabled"
              [disabled]="!r.enabled"
              (pointermove)="r.enabled && active.set(r.id)"
              (mousedown)="$event.preventDefault()"
              (click)="r.enabled && picked.emit(r.id)"
            >
              <span class="label" [class.mono]="r.mono">{{ r.label }}</span>
              @if (r.description) {
                <span class="desc">{{ r.description }}</span>
              }
              @if (r.hint) {
                <span class="hint">{{ r.hint }}</span>
              }
            </button>
          }
        </div>
      }
    </div>
  `,
  styles: [
    PICKER_STYLES,
    `
    :host { display: block; position: relative; }
    .panel { position: static; width: 100%; max-height: 50vh; overflow-y: auto; padding: 4px; outline: 0; box-sizing: border-box; }
    .heading { padding: 8px 10px 4px; font-size: 11px; color: var(--text-3); }
    .note { padding: 2px 10px 4px; font-size: 12px; color: var(--text-2); }
    /* One line per row: the name never wraps, the description takes what is left, a long hint is cut. */
    .row { gap: 10px; }
    .label { flex: none; white-space: nowrap; }
    .desc { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); }
    .hint {
      margin-left: auto; padding-left: 12px; flex: 0 1 auto; min-width: 0; max-width: 30%;
      overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: 11px;
    }
  `,
  ],
})
export class CommandMenuComponent {
  readonly sections = input.required<MenuSection[]>();
  /** DOM id of the listbox, for `aria-controls` on a textarea that keeps focus. */
  readonly listId = input<string>('hmx-cmd-list');
  readonly ariaLabel = input<string>('Commands');
  readonly picked = output<string>();
  readonly closed = output<void>();

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly active = signal<string | null>(null);
  protected readonly activeId = this.active.asReadonly();
  /** DOM id of the active row, for `aria-activedescendant` on a textarea that keeps focus. */
  readonly activeDomId = computed(() => (this.active() ? 'hmx-cmd-' + this.active() : null));

  constructor() {
    // New sections: back to the first enabled row.
    effect(() => {
      this.sections();
      untracked(() => this.reset());
    });
    // Keep the active row visible.
    effect(() => {
      const id = this.active();
      if (!id) return;
      queueMicrotask(() => this.host.nativeElement.querySelector(`[data-id="${CSS.escape(id)}"]`)?.scrollIntoView?.({ block: 'nearest' }));
    });
  }

  private enabledIds(): string[] {
    return this.sections().flatMap((s) => s.rows.filter((r) => r.enabled).map((r) => r.id));
  }

  /** Focus the listbox so the menu handles its own keys. */
  focus(): void {
    this.host.nativeElement.querySelector<HTMLElement>('[role=listbox]')?.focus({ preventScroll: true });
  }

  reset(): void {
    this.active.set(this.enabledIds()[0] ?? null);
  }

  move(delta: 1 | -1): void {
    const ids = this.enabledIds();
    if (!ids.length) return;
    const i = ids.indexOf(this.active() ?? '');
    const next = i < 0 ? 0 : Math.min(ids.length - 1, Math.max(0, i + delta));
    this.active.set(ids[next]);
  }

  pickActive(): boolean {
    const id = this.active();
    if (!id) return false;
    this.picked.emit(id);
    return true;
  }

  onKey(e: KeyboardEvent): void {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      this.move(e.key === 'ArrowDown' ? 1 : -1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      this.pickActive();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      this.closed.emit();
    }
  }
}
