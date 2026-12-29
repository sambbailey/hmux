import { computed, Injectable } from '@angular/core';
import { OpenQuestion, Reply } from '../open-question';
import { MachineLists } from './machine-lists';
import { Asked } from './wall-questions';

/** How long an answer may take. */
const REPLY_MS = 15_000;
/** The answer was sent and its reply was not seen. */
const UNKNOWN = new Set(['connection lost', 'closed', 'timed out']);
export const NO_REPLY = 'No reply. If the answer did not arrive, the question stays here.';

/** What agents and tickets wait on the owner for, here and on every connected remote. */
@Injectable({ providedIn: 'root' })
export class OpenQuestionsService extends MachineLists<OpenQuestion> {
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
    super('open_questions', ['board-changed', 'acp-state']);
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
