import { Injectable, inject, signal } from '@angular/core';
import { HmuxApi } from '../api.service';

export type GitTab = 'history' | 'changes';

/**
 * The Git view (all branches, graph, commit detail; and the main checkout's
 * changes) replaces the tab area while open, like the board. Anything can
 * open it: the title-bar pill, ⌘G, the palette, a ticket's Commits tab.
 */
@Injectable({ providedIn: 'root' })
export class GitViewService {
  readonly visible = signal(false);
  readonly tab = signal<GitTab>('history');
  /** Branch to pick out once the graph loads (from a ticket). */
  readonly focusBranch = signal<string | null>(null);
  /** Open Changes with the push confirm showing. */
  readonly autoPush = signal(false);

  private readonly api = inject(HmuxApi);
  /** When the last fetch finished (ms), per workspace. */
  readonly fetchedAt = signal<Record<string, number>>({});
  readonly fetching = signal(false);
  /** Bumped when git state changed (fetch, pull, switch): views reload. */
  readonly tick = signal(0);

  /** Fetch from the remotes; `quiet` swallows errors (the background fetch). */
  async fetch(ws: string, quiet = false): Promise<void> {
    if (this.fetching()) return;
    this.fetching.set(true);
    try {
      await this.api.gitFetch(ws);
      this.fetchedAt.update((m) => ({ ...m, [ws]: Date.now() }));
      this.tick.update((n) => n + 1);
    } catch (e) {
      if (!quiet) throw e;
    } finally {
      this.fetching.set(false);
    }
  }

  show(opts: { tab?: GitTab; branch?: string | null; push?: boolean } = {}): void {
    this.tab.set(opts.push ? 'changes' : (opts.tab ?? 'history'));
    this.autoPush.set(!!opts.push);
    this.focusBranch.set(opts.branch ?? null);
    this.visible.set(true);
  }

  hide(): void {
    this.visible.set(false);
    this.autoPush.set(false);
  }
}
