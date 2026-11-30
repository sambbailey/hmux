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
    <div class="wrap" [class.plain]="!hasDetails()">
    <div
      class="hmx-pop panel"
      role="listbox"
      [id]="listId()"
      tabindex="-1"
      [attr.aria-label]="ariaLabel()"
      [attr.aria-activedescendant]="activeDomId()"
      [attr.aria-describedby]="detail() ? detailId() : null"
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
            </button>
          }
        </div>
      }
    </div>
    @if (detail(); as d) {
      <div class="hmx-pop card" [id]="detailId()">
        @if (d.description) {
          <div class="d-desc">{{ d.description }}</div>
        }
        @if (d.hint) {
          <div class="d-hint">{{ d.label }} {{ d.hint }}</div>
        }
      </div>
    }
    </div>
  `,
  styles: [
    PICKER_STYLES,
    `
    :host { display: block; position: relative; container-type: inline-size; }
    .wrap { display: flex; align-items: flex-start; gap: 8px; }
    .panel {
      position: static; flex: 0 1 auto; width: fit-content; min-width: min(200px, 100%); max-width: 50%;
      max-height: 50vh; overflow-y: auto; padding: 4px; outline: 0; box-sizing: border-box;
    }
    /* No row has details (the ⋯ menu): the list fills the menu, as before the card existed. */
    .wrap.plain .panel { width: 100%; max-width: 100%; }
    .heading { padding: 8px 10px 4px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .note { padding: 2px 10px 4px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .row { gap: 10px; }
    .label { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .card {
      position: static; flex: 1 1 0; min-width: 0; max-height: 50vh; overflow-y: auto; padding: 10px 12px;
      line-height: 1.45; user-select: text; -webkit-user-select: text; overflow-wrap: anywhere;
    }
    .d-desc { color: var(--text); }
    .d-hint { margin-top: 6px; font-family: var(--mono, ui-monospace, monospace); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .d-desc:first-child + .d-hint { margin-top: 8px; }
    .d-hint:first-child { margin-top: 0; }
    @container (max-width: 520px) {
      .wrap { flex-direction: column; }
      .panel { max-width: 100%; }
      .card { flex: none; width: 100%; max-height: 25vh; }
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

  /** Row whose description/hint the card shows; null when it has neither. */
  protected readonly detail = computed(() => {
    const id = this.active();
    const r = id ? this.sections().flatMap((s) => s.rows).find((x) => x.id === id) : undefined;
    return r && (r.description || r.hint) ? r : null;
  });
  protected readonly detailId = computed(() => this.listId() + '-detail');
  /** Some row has a description or hint, so the list leaves room for the card. */
  protected readonly hasDetails = computed(() =>
    this.sections().some((s) => s.rows.some((r) => r.description || r.hint)),
  );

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
