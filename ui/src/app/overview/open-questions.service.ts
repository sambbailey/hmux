import { computed, effect, inject, Injectable, signal, untracked } from '@angular/core';
import { OpenQuestion, Reply } from '../open-question';
import { RemotesService } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { Asked } from './wall-questions';

/** Several changes at once are one look. */
const BURST_MS = 100;
/** How long an answer may take. */
const REPLY_MS = 15_000;
/** The answer was sent and its reply was not seen. */
const UNKNOWN = new Set(['connection lost', 'closed', 'timed out']);
export const NO_REPLY = 'No reply. If the answer did not arrive, the question stays here.';

/** What agents and tickets wait on the owner for, here and on every connected remote. */
@Injectable({ providedIn: 'root' })
export class OpenQuestionsService {
  private readonly router = inject(RoutingTransport);
  private readonly remotes = inject(RemotesService);

  private readonly lists = signal<Record<string, OpenQuestion[]>>({});
  /** Per machine, the latest look: an older list that lands late is dropped. */
  private readonly seq = new Map<string, number>();
  private burst: ReturnType<typeof setTimeout> | null = null;
  private watchers = 0;
  private stop: (() => void) | null = null;

  private readonly up = computed(
    () => {
      const status = this.remotes.status();
      return [LOCAL, ...this.remotes.remotes().map((r) => r.id).filter((id) => status[id]?.state === 'connected')];
    },
    { equal: (a, b) => a.join() === b.join() },
  );

  /** The longest-waiting first, each with the machine it came from. */
  readonly open = computed<Asked[]>(() => {
    const lists = this.lists();
    return this.up()
      .flatMap((connection) => (lists[connection] ?? []).map((q) => ({ connection, q })))
      .sort((a, b) => a.q.askedMs - b.q.askedMs);
  });

  /** The machines that say which agent asks what. An older hmux does not know the call, or leaves the agent out. */
  readonly heard = computed<ReadonlySet<string>>(
    () => new Set(Object.entries(this.lists()).flatMap(([id, l]) => (l.every((q) => q.kind === 'ticket' || q.agentId) ? [id] : []))),
  );

  constructor() {
    effect(() => {
      const up = this.up();
      untracked(() => {
        // One that comes back has moved on meanwhile.
        this.lists.update((l) => Object.fromEntries(Object.entries(l).filter(([id]) => up.includes(id))));
        this.soon();
      });
    });
  }

  /** Keep `open` fresh until the returned function is called. */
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
    const offs = ['board-changed', 'acp-state'].map((e) => this.router.on(e, () => this.soon()));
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

  private soon(): void {
    if (!this.watchers) return;
    this.burst ??= setTimeout(() => {
      this.burst = null;
      for (const id of this.up()) this.look(id);
    }, BURST_MS);
  }

  private look(id: string): void {
    const n = this.next(id);
    this.router.call<OpenQuestion[]>('open_questions', { connectionId: id }).then(
      (list) => {
        if (this.seq.get(id) === n) this.lists.update((l) => ({ ...l, [id]: list }));
      },
      // An older hmux does not know the call; a dropped one is asked again when it is back.
      () => {},
    );
  }

  private next(id: string): number {
    const n = (this.seq.get(id) ?? 0) + 1;
    this.seq.set(id, n);
    return n;
  }

  /** `gone`: already answered, nothing was sent. Rejects with a sentence to show; it is never sent again by itself. */
  async answer(connection: string, key: string, reply: Reply): Promise<'answered' | 'gone'> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const sent = this.router.call<{ answered: boolean }>('answer_open_question', { connectionId: connection, key, reply });
      const late = new Promise<never>((_, no) => (timer = setTimeout(() => no('timed out'), REPLY_MS)));
      const { answered } = await Promise.race([sent, late]);
      // A look still under way predates the answer.
      this.next(connection);
      this.lists.update((l) => ({ ...l, [connection]: (l[connection] ?? []).filter((q) => q.key !== key) }));
      return answered ? 'answered' : 'gone';
    } catch (e) {
      const why = typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not send the answer.';
      throw UNKNOWN.has(why) ? NO_REPLY : why;
    } finally {
      clearTimeout(timer);
      this.soon();
    }
  }
}
