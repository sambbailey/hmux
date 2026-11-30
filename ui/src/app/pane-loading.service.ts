import { Injectable, signal } from '@angular/core';

/** Agents whose terminal pane is still connecting; the tab flashes their dot. */
@Injectable({ providedIn: 'root' })
export class PaneLoading {
  readonly ids = signal<ReadonlySet<string>>(new Set());

  set(id: string, loading: boolean): void {
    const cur = this.ids();
    if (cur.has(id) === loading) return;
    const next = new Set(cur);
    if (loading) next.add(id);
    else next.delete(id);
    this.ids.set(next);
  }
}
