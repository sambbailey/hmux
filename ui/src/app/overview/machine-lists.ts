import { computed, effect, inject, signal, untracked } from '@angular/core';
import { RemotesService } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';

/** Several changes at once are one look. */
const BURST_MS = 100;

/**
 * One list per machine, asked for again when an event says it changed, while
 * somebody watches. A machine that is gone, or too old for `method`, has none.
 */
export abstract class MachineLists<T> {
  protected readonly router = inject(RoutingTransport);
  private readonly remotes = inject(RemotesService);

  protected readonly lists = signal<Record<string, T[]>>({});
  /** Per machine, the latest look: an older list that lands late is dropped. */
  private readonly seq = new Map<string, number>();
  /** Looks under way, and the machines to look at once more after theirs. */
  private readonly flying = new Map<string, symbol>();
  private readonly again = new Set<string>();
  private burst: ReturnType<typeof setTimeout> | null = null;
  private watchers = 0;
  private stop: (() => void) | null = null;

  /** Connected machines, this one first. */
  readonly up = computed(
    () => {
      const status = this.remotes.status();
      return [LOCAL, ...this.remotes.remotes().map((r) => r.id).filter((id) => status[id]?.state === 'connected')];
    },
    { equal: (a, b) => a.join() === b.join() },
  );

  /** Machines that have answered. */
  readonly loaded = computed<ReadonlySet<string>>(() => new Set(Object.keys(this.lists())));

  protected constructor(
    private readonly method: string,
    private readonly events: string[],
  ) {
    effect(() => {
      const up = this.up();
      untracked(() => {
        // One that comes back has moved on meanwhile.
        this.lists.update((l) => Object.fromEntries(Object.entries(l).filter(([id]) => up.includes(id))));
        for (const id of this.flying.keys()) if (!up.includes(id)) this.flying.delete(id);
        this.soon();
      });
    });
  }

  /** Keep the lists fresh until the returned function is called. */
  watch(): () => void {
    if (++this.watchers === 1) this.start();
    let done = false;
    return () => {
      if (done) return;
      done = true;
      if (--this.watchers === 0) this.stop?.();
    };
  }

  private start(): void {
    const offs = this.events.map((e) => this.router.on(e, () => this.soon()));
    const resync = this.router.resync$.subscribe(() => this.soon());
    this.stop = () => {
      this.stop = null;
      for (const off of offs) void off.then((f) => f());
      resync.unsubscribe();
      if (this.burst) clearTimeout(this.burst);
      this.burst = null;
    };
    this.soon();
  }

  protected soon(): void {
    if (!this.watchers) return;
    this.burst ??= setTimeout(() => {
      this.burst = null;
      for (const id of this.up()) this.look(id);
    }, BURST_MS);
  }

  /** One at a time per machine: a busy board must not pile them up. */
  private look(id: string): void {
    if (this.flying.has(id)) return void this.again.add(id);
    this.again.delete(id);
    const mine = Symbol();
    this.flying.set(id, mine);
    const n = this.next(id);
    this.router.call<T[]>(this.method, { connectionId: id }).then(
      (list) => {
        if (this.seq.get(id) === n) this.lists.update((l) => ({ ...l, [id]: list }));
      },
      // An older hmux does not know the call; a dropped one is asked again when it is back.
      () => {},
    ).finally(() => {
      if (this.flying.get(id) !== mine) return;
      this.flying.delete(id);
      if (this.again.has(id) && this.watchers) this.look(id);
    });
  }

  /** From now on, a look still under way is too old. */
  protected next(id: string): number {
    const n = (this.seq.get(id) ?? 0) + 1;
    this.seq.set(id, n);
    return n;
  }
}
