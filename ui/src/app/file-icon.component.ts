import { ChangeDetectionStrategy, Component, computed, input, signal } from '@angular/core';
import { lightTheme } from './theme';

/** The name table loads with the first icon shown: the startup bundle is at its size limit. */
const table = signal<typeof import('./file-icon') | null>(null);
let loading: Promise<void> | null = null;
export const loadFileIcons = (): Promise<void> =>
  (loading ??= import('./file-icon').then(
    (m) => table.set(m),
    () => void (loading = null), // the next icon tries again
  ));

/** A file's or folder's icon, by its name. Decoration: the name is always written beside it. */
@Component({
  selector: 'hmx-file-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `@if (src(); as s) { <img [src]="s" [width]="size()" [height]="size()" alt="" draggable="false" /> }`,
  styles: `
    img { display: block; }
  `,
  host: { style: 'display: inline-flex; flex: none', '[style.width.px]': 'size()', '[style.height.px]': 'size()' },
})
export class FileIconComponent {
  readonly name = input.required<string>();
  readonly dir = input(false);
  readonly open = input(false);
  readonly size = input(16);
  protected readonly src = computed(() => table()?.fileIcon(this.name(), this.dir(), this.open(), lightTheme()));

  constructor() {
    void loadFileIcons();
  }
}
