import { ChangeDetectionStrategy, Component, ElementRef, computed, input, output, signal, viewChild } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { SelectComponent, type SelectOption } from './select.component';
import { THEMES, type ResolvedTheme, type ThemeId, type ThemeKind, type ThemePair } from './theme';

type Filter = 'all' | 'dark' | 'light';
/** Cards per grid row (arrow up/down step). */
const COLS = 3;

/**
 * Settings → Appearance theme picker: one radio card per theme, each a small
 * live window drawn with that theme's own tokens (`data-theme` on the mini).
 * Hover or arrow keys preview the whole app (`previewed`); click / Enter /
 * Space saves (`changed`); leaving the grid or Esc drops the preview. While
 * System is chosen, two selects pick the dark and light theme it switches
 * between (`pairChanged`). Mock: docs/design/theme-picker-mock.html.
 */
@Component({
  selector: 'hmx-theme-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NgTemplateOutlet, SelectComponent],
  template: `
    <div class="seg" role="group" aria-label="Show themes">
      @for (f of filters; track f.id) {
        <button type="button" [attr.aria-pressed]="filter() === f.id" (click)="setFilter(f.id)">{{ f.label }}</button>
      }
    </div>
    <div #grid class="grid" role="radiogroup" aria-label="Theme" (mouseleave)="endPreview()" (focusout)="onFocusOut($event)" (keydown)="onKeydown($event)">
      @for (t of shown(); track t.id) {
        <button
          type="button"
          class="card"
          role="radio"
          [attr.data-id]="t.id"
          [attr.aria-checked]="t.id === value()"
          [tabIndex]="t.id === tabStop() ? 0 : -1"
          (mouseenter)="preview(t.id)"
          (focus)="preview(t.id)"
          (click)="changed.emit(t.id)"
        >
          @if (t.id === 'system') {
            <span class="hmx-theme-mini split">
              <span class="hmx-theme-mini" [attr.data-theme]="pair().dark"><ng-container [ngTemplateOutlet]="win" /></span>
              <span class="hmx-theme-mini" [attr.data-theme]="pair().light"><ng-container [ngTemplateOutlet]="win" /></span>
            </span>
          } @else {
            <span class="hmx-theme-mini" [attr.data-theme]="t.id"><ng-container [ngTemplateOutlet]="win" /></span>
          }
          <span class="meta">
            <svg class="check" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 6.5l2.2 2.2 4.8-5" /></svg>
            <span class="name">{{ t.label }}</span>
            <span class="kind">{{ kindLabel[t.kind] }}</span>
          </span>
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
    <ng-template #win>
      <span class="side" aria-hidden="true"><i class="on"></i><i></i><i></i></span>
      <span class="main" aria-hidden="true">
        <span class="tabs">
          <span class="tab sel"><b class="star">✻</b>api<i class="dot needs"></i></span>
          <span class="tab">web<i class="dot done"></i></span>
          <span class="tab">db<i class="dot stopped"></i></span>
        </span>
        <span class="term">
          <span><s>~/agmen</s>&ngsp;<em class="qa">main</em> $ cargo test</span>
          <span><em class="done">✓</em> runtime::queue <s>0.4s</s></span>
          <span><em class="needs">warn</em> unused import</span>
          <span><em class="stopped">✗</em> acp::resume panicked</span>
        </span>
      </span>
    </ng-template>
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 12px; }
    .seg { align-self: flex-start; display: inline-flex; gap: 2px; padding: 2px; border: 1px solid var(--border); border-radius: 8px; }
    .seg button { font: inherit; font-size: calc(12px * var(--text-scale, 1)); padding: 3px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .seg button:hover { color: var(--text-2); }
    .seg button[aria-pressed='true'] { background: var(--selected); color: var(--text); }
    .seg button:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--accent-halo); }
    .grid { display: grid; grid-template-columns: repeat(${COLS}, minmax(0, 1fr)); gap: 8px; }
    .card { all: unset; display: flex; flex-direction: column; gap: 6px; padding: 6px 6px 8px; border-radius: 10px; }
    .card:hover { background: var(--hover); }
    .card[aria-checked='true'] { background: var(--selected); }
    .card:focus-visible { box-shadow: 0 0 0 2px var(--accent-halo); }
    .meta { display: flex; align-items: center; gap: 6px; padding: 0 4px; min-width: 0; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); white-space: nowrap; }
    .name { overflow: hidden; text-overflow: ellipsis; }
    .card[aria-checked='true'] .meta { color: var(--text); }
    .check { flex: none; visibility: hidden; }
    .card[aria-checked='true'] .check { visibility: visible; }
    .kind { margin-left: auto; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .pair { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    @media (prefers-reduced-motion: reduce) { .card { transition: none; } }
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

  private readonly grid = viewChild.required<ElementRef<HTMLElement>>('grid');
  protected readonly filter = signal<Filter>('all');
  protected readonly filters: { id: Filter; label: string }[] = [
    { id: 'all', label: 'All' },
    { id: 'dark', label: 'Dark' },
    { id: 'light', label: 'Light' },
  ];
  protected readonly kindLabel: Record<ThemeKind, string> = { auto: 'Auto', dark: 'Dark', light: 'Light' };
  protected readonly shown = computed(() => {
    const f = this.filter();
    return THEMES.filter((t) => f === 'all' || t.kind === 'auto' || t.kind === f);
  });
  /** The one card in the tab order: the saved theme when shown, else the first card. */
  protected readonly tabStop = computed(() => {
    const ids = this.shown().map((t) => t.id);
    return ids.includes(this.value()) ? this.value() : ids[0];
  });
  protected readonly darkOptions = kindOptions('dark');
  protected readonly lightOptions = kindOptions('light');
  /** A preview is showing (Esc and leaving end it). */
  private previewing = false;

  protected setFilter(f: Filter): void {
    this.filter.set(f);
  }

  protected preview(id: ThemeId): void {
    this.previewing = true;
    this.previewed.emit(id);
  }

  protected endPreview(): void {
    if (!this.previewing) return;
    // Keyboard focus still inside keeps its card previewed.
    if (this.grid().nativeElement.contains(document.activeElement)) return;
    this.previewing = false;
    this.previewEnded.emit();
  }

  protected onFocusOut(e: FocusEvent): void {
    if (this.grid().nativeElement.contains(e.relatedTarget as Node | null)) return;
    queueMicrotask(() => this.endPreview());
  }

  protected setPair(side: 'dark' | 'light', id: string): void {
    this.pairChanged.emit({ ...this.pair(), [side]: id as ResolvedTheme });
  }

  protected onKeydown(e: KeyboardEvent): void {
    const cards = Array.from(this.grid().nativeElement.querySelectorAll<HTMLButtonElement>('[role=radio]'));
    const i = cards.indexOf(document.activeElement as HTMLButtonElement);
    if (i < 0) return;
    const step: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: COLS, ArrowUp: -COLS };
    let next = -1;
    if (e.key in step) next = Math.max(0, Math.min(cards.length - 1, i + step[e.key]));
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = cards.length - 1;
    if (next >= 0) {
      e.preventDefault();
      cards[next].focus();
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      this.changed.emit(cards[i].dataset['id'] as ThemeId);
    } else if (e.key === 'Escape' && this.previewing) {
      // Like an open dropdown, the first Esc only drops the preview.
      e.preventDefault();
      e.stopPropagation();
      this.previewing = false;
      this.previewEnded.emit();
    }
  }
}

function kindOptions(kind: 'dark' | 'light'): SelectOption[] {
  return THEMES.filter((t) => t.kind === kind).map((t) => ({ value: t.id, label: t.label }));
}
