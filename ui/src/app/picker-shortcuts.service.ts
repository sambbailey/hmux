import { Injectable, signal } from '@angular/core';
import { PickerCategory } from './picker-cycle';

/**
 * Carries a ⌘K "Model… / Effort… / Mode…" pick to the chat pane of the tab
 * it names: that pane opens the matching footer picker.
 */
@Injectable({ providedIn: 'root' })
export class PickerShortcuts {
  /** The latest request; `seq` makes a repeat of the same request a new value. */
  readonly request = signal<{ agentId: string; category: PickerCategory; seq: number } | null>(null);

  ask(agentId: string, category: PickerCategory): void {
    this.request.update((r) => ({ agentId, category, seq: (r?.seq ?? 0) + 1 }));
  }
}
