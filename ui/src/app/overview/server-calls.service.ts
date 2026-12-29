import { computed, inject, Injectable, signal } from '@angular/core';
import { RemotesService } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';

const POLL_MS = 3_000;
const TERMINAL_LINES = 200;

interface LastAction {
  agentId: string;
  action: string;
}

/** What Overview asks each machine for itself. An older hmux does not know these: it is left out, quietly. */
@Injectable({ providedIn: 'root' })
export class ServerCalls {
  private readonly router = inject(RoutingTransport);
  private readonly remotes = inject(RemotesService);
  private readonly actions = signal<Record<string, LastAction[]>>({});
  /** Numbers the looks: a late answer never replaces a newer one. */
  private seq = 0;
  private readonly shown = new Map<string, number>();

  /** What each chat agent did last, by agent id. */
  readonly lastActions = computed<ReadonlyMap<string, string>>(
    () => new Map(Object.values(this.actions()).flatMap((l) => l.map((a) => [a.agentId, a.action] as const))),
  );

  /** Keep `lastActions` fresh until the returned function is called. */
  watchActions(): () => void {
    this.look();
    const timer = setInterval(() => this.look(), POLL_MS);
    return () => clearInterval(timer);
  }

  /** The last lines a terminal tab printed. */
  terminalText(agentId: string): Promise<string> {
    return this.router.call<string>('terminal_text', { agentId, tail: TERMINAL_LINES });
  }

  private look(): void {
    const n = ++this.seq;
    const status = this.remotes.status();
    const up = this.remotes.remotes().map((r) => r.id).filter((id) => status[id]?.state === 'connected');
    const ids = [LOCAL, ...up];
    this.actions.update((all) => Object.fromEntries(Object.entries(all).filter(([id]) => ids.includes(id))));
    for (const id of ids) {
      this.router.call<LastAction[]>('last_actions', { connectionId: id }).then(
        (list) => {
          if (n < (this.shown.get(id) ?? 0)) return;
          this.shown.set(id, n);
          this.actions.update((all) => ({ ...all, [id]: list }));
        },
        () => {},
      );
    }
  }
}
