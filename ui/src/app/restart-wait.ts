import { DestroyRef, Injectable, inject, signal } from '@angular/core';
import { HmuxApi } from './api.service';

/** What a waiting restart waits for: the agent's turn, its background tasks, or both. */
export function restartLabel(who: string, turn: boolean, tasks: number): string {
  const bg = tasks ? `${tasks} background ${tasks === 1 ? 'task' : 'tasks'}` : '';
  if (!bg) return `Restarts when ${who} finishes`;
  if (turn) return `Restarts when ${who} and ${bg} finish`;
  return `Restarts when ${bg} ${tasks === 1 ? 'finishes' : 'finish'}`;
}

/**
 * Chat tabs restarted while at work: the server restarts them once their work
 * is over, so a stray ⌘R loses nothing. Kept fresh from `acp-restart-wait`.
 */
@Injectable({ providedIn: 'root' })
export class RestartWait {
  private readonly api = inject(HmuxApi);
  private readonly waiting = signal<Readonly<Record<string, boolean>>>({});

  constructor() {
    // Older test doubles of the API lack these: nothing ever waits then.
    const listen = (on: () => Promise<() => void>) => Promise.resolve().then(on).catch(() => null);
    const subs = [
      listen(() => this.api.onAcpRestartWait((e) => void this.refresh(e.agentId))),
      // A server that restarted has forgotten its waiting restarts.
      listen(() => this.api.onResync(() => this.refreshWaiting())),
    ];
    inject(DestroyRef).onDestroy(() => subs.forEach((s) => void s.then((u) => u?.())));
  }

  waits(agentId: string): boolean {
    return this.waiting()[agentId] ?? false;
  }

  async refresh(agentId: string): Promise<void> {
    let on = false;
    try {
      on = await this.api.acpRestartWaits(agentId);
    } catch {
      // An older server has no waiting restarts.
    }
    if (on !== this.waits(agentId)) this.waiting.update((m) => ({ ...m, [agentId]: on }));
  }

  private refreshWaiting(): void {
    for (const [id, on] of Object.entries(this.waiting())) if (on) void this.refresh(id);
  }

  /** Restart once the tab's work is over; false when it has none, and the caller restarts it now. */
  async begin(agentId: string): Promise<boolean> {
    try {
      return await this.api.acpRestartWhenDone(agentId);
    } catch (e) {
      // A remote with an older hmux restarts at once, as it always did.
      if (String(e instanceof Error ? e.message : e).startsWith('no such method')) return false;
      throw e;
    }
  }
}
