import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';
import { SelectComponent, type SelectOption } from './select.component';
import { THEMES, type ResolvedTheme, type ThemeId, type ThemePair } from './theme';

/**
 * Settings → Appearance theme picker: one `hmx-select` listing every theme by
 * name (System, then dark, then light). ↑/↓ in the open list previews the
 * whole app (`previewed`); Enter / click saves (`changed`); Esc, Tab or
 * clicking away drops the preview (`previewEnded`). Hover does not preview.
 * While System is chosen, two selects pick the dark and light theme it
 * switches between (`pairChanged`).
 */
@Component({
  selector: 'hmx-theme-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [SelectComponent],
  template: `
    <hmx-select
      ariaLabel="Theme"
      [options]="options"
      [value]="value()"
      (changed)="changed.emit($any($event))"
      (previewed)="previewed.emit($any($event))"
      (previewEnded)="previewEnded.emit()"
    />
    @if (value() === 'system') {
      <div class="pair">
        <span>System switches between</span>
        <hmx-select ariaLabel="System dark theme" [options]="darkOptions" [value]="pair().dark" (changed)="setPair('dark', $event)" />
        <span>and</span>
        <hmx-select ariaLabel="System light theme" [options]="lightOptions" [value]="pair().light" (changed)="setPair('light', $event)" />
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; align-items: flex-end; gap: 8px; }
    .pair { display: flex; align-items: center; gap: 8px; white-space: nowrap; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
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

  protected readonly options: SelectOption[] = THEMES.map((t) => ({ value: t.id, label: t.label }));
  protected readonly darkOptions = kindOptions('dark');
  protected readonly lightOptions = kindOptions('light');

  protected setPair(side: 'dark' | 'light', id: string): void {
    this.pairChanged.emit({ ...this.pair(), [side]: id as ResolvedTheme });
  }
}

function kindOptions(kind: 'dark' | 'light'): SelectOption[] {
  return THEMES.filter((t) => t.kind === kind).map((t) => ({ value: t.id, label: t.label }));
}
