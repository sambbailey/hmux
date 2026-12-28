/** How long a link that still works may take to answer. */
export const ANSWER_MS = 2500;

export interface Resumable {
  ids(): string[];
  /** Rejects or never settles when the link is dead. */
  ask(id: string): Promise<unknown>;
  /** A new tunnel and a new link. */
  renew(id: string): Promise<void>;
}

/** iOS cuts connections in the background without a word: ask each one, and renew what is silent. */
export async function resume(r: Resumable): Promise<void> {
  await Promise.all(
    r.ids().map(async (id) => {
      const late = new Promise((_, no) => setTimeout(() => no(new Error('late')), ANSWER_MS));
      try {
        await Promise.race([r.ask(id), late]);
      } catch {
        await r.renew(id);
      }
    }),
  );
}
