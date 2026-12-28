import { Injectable, signal } from '@angular/core';

/**
 * Overview: every workspace and its agents on one screen. It lies over whatever
 * is open (tabs, board, Git) and changes none of it. ⌥⌘0 toggles it.
 */
@Injectable({ providedIn: 'root' })
export class OverviewViewService {
  readonly visible = signal(false);
  /** The agent open in the side panel. */
  readonly panel = signal<string | null>(null);

  open(): void {
    this.visible.set(true);
  }

  close(): void {
    this.panel.set(null);
    this.visible.set(false);
  }
}
