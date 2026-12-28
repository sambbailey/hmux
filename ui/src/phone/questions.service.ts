import { DestroyRef, Injectable, computed, effect, inject, signal, untracked } from '@angular/core';
import { RemotesService } from '../app/remotes.service';
import { RoutingTransport } from '../app/transport-routing';
import { OpenQuestion, Reply } from './questions';

export interface Machine {
  id: string;
  name: string;
  up: boolean;
  /** When its questions were last read. */
  lastSeen: number | null;
  error: string | null;
  /** What to tell the owner: the error, or that it has not answered for a while. */
  trouble: string | null;
}
export interface Waiting {
  machine: Machine;
  q: OpenQuestion;
}

/** Several changes at once are one fetch. */
const BURST_MS = 100;
/** How long an answer may take, then how long to find out what became of it. */
const REPLY_MS = 15_000;
const CHECK_MS = 10_000;
const RETRY_MS = 500;
/** Connecting for longer than this is said to be trouble. */
const PATIENCE_MS = 10_000;
const TICK_MS = 1000;
const SILENT = 'It did not answer. Check that WireGuard is on and the machine is awake.';
/** The answer was sent and its reply was not seen. */
const UNKNOWN = new Set(['connection lost', 'closed', 'timed out']);

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** What every connected machine waits on the owner for. */
@Injectable({ providedIn: 'root' })
export class QuestionsService {
  private readonly remotes = inject(RemotesService);
  private readonly router = inject(RoutingTransport);

  private readonly lists = signal<Record<string, OpenQuestion[]>>({});
  private readonly seen = signal<Record<string, number>>({});
  private readonly outdated = signal<Record<string, boolean>>({});
  /** Per machine, the latest fetch: an older reply that lands late is dropped. */
  private readonly seq = new Map<string, number>();
  private burst: ReturnType<typeof setTimeout> | null = null;

  /** A slow clock, for ages and patience. */
  readonly now = signal(Date.now());
  /** Since when each machine that is not up has been so. */
  private readonly downSince = signal<Record<string, number>>({});

  readonly machines = computed<Machine[]>(() =>
    this.remotes.remotes().map((r) => {
      const st = this.remotes.status()[r.id];
      const up = st?.state === 'connected';
      const error = up && this.outdated()[r.id] ? `Update hmux on ${r.name}.` : (st?.error ?? null);
      const since = this.downSince()[r.id];
      const silent = !up && since !== undefined && this.now() - since >= PATIENCE_MS;
      return {
        id: r.id,
        name: r.name,
        up,
        lastSeen: this.seen()[r.id] ?? null,
        error,
        trouble: error ?? (silent ? SILENT : null),
      };
    }),
  );

  /** The longest-waiting first. A machine that is down keeps what it last said. */
  readonly waiting = computed<Waiting[]>(() =>
    this.machines()
      .flatMap((machine) => (this.lists()[machine.id] ?? []).map((q) => ({ machine, q })))
      .sort((a, b) => a.q.askedMs - b.q.askedMs),
  );

  private readonly up = computed(() =>
    this.machines()
      .filter((m) => m.up)
      .map((m) => m.id)
      .join(' '),
  );

  constructor() {
    const tick = setInterval(() => this.now.set(Date.now()), TICK_MS);
    inject(DestroyRef).onDestroy(() => clearInterval(tick));
    effect(() => {
      const status = this.remotes.status();
      const down = this.remotes.remotes().filter((r) => status[r.id]?.state !== 'connected');
      untracked(() => this.downSince.update((was) => Object.fromEntries(down.map((r) => [r.id, was[r.id] ?? Date.now()]))));
    });
    for (const event of ['board-changed', 'acp-state']) void this.router.on(event, () => this.soon());
    this.router.resync$.subscribe(() => this.soon());
    effect(() => {
      if (this.up()) untracked(() => this.soon());
    });
  }

  private soon(): void {
    this.burst ??= setTimeout(() => {
      this.burst = null;
      void this.refresh();
    }, BURST_MS);
  }

  async refresh(): Promise<void> {
    await Promise.all(this.machines().map((m) => (m.up ? this.fetch(m.id) : null)));
  }

  /** What it says now, or null when that cannot be known. */
  private async fetch(id: string): Promise<OpenQuestion[] | null> {
    const n = this.next(id);
    try {
      const list = await this.router.call<OpenQuestion[]>('open_questions', { connectionId: id });
      if (this.seq.get(id) !== n) return null;
      this.lists.update((l) => ({ ...l, [id]: list }));
      this.seen.update((s) => ({ ...s, [id]: Date.now() }));
      this.outdated.update((o) => ({ ...o, [id]: false }));
      return list;
    } catch (e) {
      if (String(e).includes('no such method')) this.outdated.update((o) => ({ ...o, [id]: true }));
      return null;
    }
  }

  private next(id: string): number {
    const n = (this.seq.get(id) ?? 0) + 1;
    this.seq.set(id, n);
    return n;
  }

  /** `gone`: it had already been answered. Rejects with a sentence to show. */
  async answer(w: Waiting, reply: Reply): Promise<'answered' | 'gone'> {
    const { id, name } = w.machine;
    const key = w.q.key;
    if (!this.machines().some((m) => m.id === id && m.up)) throw `Not connected to ${name}.`;
    try {
      const sent = this.router.call<{ answered: boolean }>('answer_open_question', { connectionId: id, key, reply });
      const late = wait(REPLY_MS).then(() => Promise.reject('timed out'));
      const { answered } = await Promise.race([sent, late]);
      this.drop(id, key);
      return answered ? 'answered' : 'gone';
    } catch (e) {
      if (e === 'not connected') throw `Not connected to ${name}.`;
      if (!UNKNOWN.has(e as string)) throw e;
    }
    // Never sent again by itself: the list says whether it arrived.
    for (const until = Date.now() + CHECK_MS; Date.now() < until; await wait(RETRY_MS)) {
      const list = await Promise.race([this.fetch(id), wait(CHECK_MS).then(() => null)]);
      if (!list) continue;
      if (list.some((q) => q.key === key)) throw 'It was not sent. Try again.';
      return 'answered';
    }
    throw `Could not tell if ${name} got it. Check again once it is connected.`;
  }

  private drop(id: string, key: string): void {
    // A fetch still in flight predates the answer.
    this.next(id);
    this.lists.update((l) => ({ ...l, [id]: (l[id] ?? []).filter((q) => q.key !== key) }));
    this.soon();
  }
}
