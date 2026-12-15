import { ChangeDetectionStrategy, Component, ElementRef, input, output, viewChild } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { SelectComponent, type SelectOption } from './select.component';
import { THEMES, type ResolvedTheme, type ThemeId, type ThemePair } from './theme';
import { TERMINAL_THEMES } from './terminal-themes';

interface Option {
  theme: (typeof THEMES)[number];
  /** Visual column (0 or 1) within its group, for Up/Down. */
  col: number;
}

/**
 * Settings → Appearance theme picker: a two-column list of radio rows, each a
 * small swatch (the theme's terminal background with its red / green / yellow
 * / blue) and the name. System first, then a Dark and a Light group. Hover or
 * focus previews the whole app (`previewed`); click / Enter / Space saves
 * (`changed`); leaving the list or Esc drops the preview. While System is
 * chosen, two selects pick the dark and light theme it switches between
 * (`pairChanged`). Mock: docs/design/theme-swatch-list-mock.html.
 */
@Component({
  selector: 'hmx-theme-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NgTemplateOutlet, SelectComponent],
  template: `
    <div #list class="list" role="radiogroup" aria-label="Theme" (mouseleave)="endPreview()" (focusout)="onFocusOut($event)" (keydown)="onKeydown($event)">
      @for (o of options; track o.theme.id; let i = $index) {
        @if (o.theme.kind !== options[i - 1]?.theme?.kind && o.theme.kind !== 'auto') {
          <div class="cap">{{ o.theme.kind === 'dark' ? 'Dark' : 'Light' }}</div>
        }
        <button
          type="button"
          class="opt"
          role="radio"
          [attr.data-id]="o.theme.id"
          [attr.aria-checked]="o.theme.id === value()"
          [tabIndex]="o.theme.id === value() ? 0 : -1"
          (mouseenter)="preview(o.theme.id)"
          (focus)="preview(o.theme.id)"
          (click)="changed.emit(o.theme.id)"
        >
          @if (o.theme.id === 'system') {
            <span class="hmx-theme-swatch split">
              <ng-container [ngTemplateOutlet]="sw" [ngTemplateOutletContext]="{ $implicit: pair().dark }" />
              <ng-container [ngTemplateOutlet]="sw" [ngTemplateOutletContext]="{ $implicit: pair().light }" />
            </span>
          } @else {
            <ng-container [ngTemplateOutlet]="sw" [ngTemplateOutletContext]="{ $implicit: o.theme.id }" />
          }
          <span class="name">{{ o.theme.label }}</span>
          <svg class="check" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5 10 17 19 7" /></svg>
        </button>
      }
    </div>
    @if (value() === 'system') {
      <div class="pair">
        <span>System switches between</span>
        <hmx-select ariaLabel="System dark theme" [options]="darkOptions" [value]="pair().dark" (changed)="setPair('dark', $event)" />
        <span>and</span>
        <hmx-select ariaLabel="System light theme" [options]="lightOptions" [value]="pair().light" (changed)="setPair('light', $event)" />
      </div>
    }
    <ng-template #sw let-id>
      <span class="hmx-theme-swatch" aria-hidden="true" [style.background]="palette(id).background">
        @for (c of bars(id); track $index) {
          <i [style.background]="c"></i>
        }
      </span>
    </ng-template>
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 12px; }
    .list { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 2px 8px; }
    .cap { grid-column: 1 / -1; padding: 8px 8px 2px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .opt { all: unset; display: flex; align-items: center; gap: 10px; min-width: 0; height: 32px; padding: 0 8px; border-radius: 6px; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1)); }
    .opt:hover { background: var(--hover); color: var(--text); }
    .opt[aria-checked='true'] { background: var(--selected); color: var(--text); }
    .opt:focus-visible { box-shadow: 0 0 0 2px var(--accent-halo); }
    .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .check { flex: none; margin-left: auto; color: var(--text-2); visibility: hidden; }
    .opt[aria-checked='true'] .check { visibility: visible; }
    .pair { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class ThemePickerComponent {
  /** The saved theme. */
  readonly value = input.required<ThemeId>();
  /** The saved System pair. */
  readonly pair = input.required<ThemePair>();
  readonly changed = output<ThemeId>();
  readonly pairChanged = output<ThemePair>();
  readonly previewed = output<ThemeId>();
  readonly previewEnded = output<void>();

  private readonly list = viewChild.required<ElementRef<HTMLElement>>('list');
  /** System, then the dark themes, then the light ones; columns restart in each group. */
  protected readonly options: Option[] = (['auto', 'dark', 'light'] as const).flatMap((kind) =>
    THEMES.filter((t) => t.kind === kind).map((theme, i) => ({ theme, col: i % 2 })),
  );
  protected readonly darkOptions = kindOptions('dark');
  protected readonly lightOptions = kindOptions('light');
  /** A preview is showing (Esc and leaving end it). */
  private previewing = false;

  protected palette(id: ResolvedTheme) {
    return TERMINAL_THEMES[id];
  }

  protected bars(id: ResolvedTheme): string[] {
    const t = TERMINAL_THEMES[id];
    return [t.red!, t.green!, t.yellow!, t.blue!];
  }

  protected preview(id: ThemeId): void {
    this.previewing = true;
    this.previewed.emit(id);
  }

  protected endPreview(): void {
    if (!this.previewing) return;
    // Keyboard focus still inside keeps its option previewed.
    if (this.list().nativeElement.contains(document.activeElement)) return;
    this.previewing = false;
    this.previewEnded.emit();
  }

  protected onFocusOut(e: FocusEvent): void {
    if (this.list().nativeElement.contains(e.relatedTarget as Node | null)) return;
    queueMicrotask(() => this.endPreview());
  }

  protected setPair(side: 'dark' | 'light', id: string): void {
    this.pairChanged.emit({ ...this.pair(), [side]: id as ResolvedTheme });
  }

  protected onKeydown(e: KeyboardEvent): void {
    const els = Array.from(this.list().nativeElement.querySelectorAll<HTMLElement>('[role=radio]'));
    const i = els.indexOf(document.activeElement as HTMLElement);
    if (i < 0) return;
    const col = this.options[i].col;
    const sameCol = (j: number) => this.options[j].col === col;
    let next = -1;
    if (e.key === 'ArrowRight') next = Math.min(els.length - 1, i + 1);
    else if (e.key === 'ArrowLeft') next = Math.max(0, i - 1);
    else if (e.key === 'ArrowDown') next = this.options.findIndex((_, j) => j > i && sameCol(j));
    else if (e.key === 'ArrowUp') next = lastIndex(i, sameCol);
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = els.length - 1;
    else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      this.changed.emit(this.options[i].theme.id);
      return;
    } else if (e.key === 'Escape' && this.previewing) {
      // Like an open dropdown, the first Esc only drops the preview.
      e.preventDefault();
      e.stopPropagation();
      this.previewing = false;
      this.previewEnded.emit();
      return;
    } else return;
    e.preventDefault();
    if (next >= 0) els[next].focus();
  }
}

/** The nearest index below `i` that passes `ok`, or -1. */
function lastIndex(i: number, ok: (j: number) => boolean): number {
  for (let j = i - 1; j >= 0; j--) if (ok(j)) return j;
  return -1;
}

function kindOptions(kind: 'dark' | 'light'): SelectOption[] {
  return THEMES.filter((t) => t.kind === kind).map((t) => ({ value: t.id, label: t.label }));
}
