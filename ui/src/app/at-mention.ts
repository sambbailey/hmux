import { chipAgent } from './at-agents';

/** The `@…` being typed: where it is in the draft, and what follows the `@` up to the caret. */
export interface AtQuery {
  start: number;
  /** The end of the word the caret is in. */
  end: number;
  query: string;
}

/**
 * The `@…` the caret is in, if any. The `@` starts a word, so an email address
 * is not one, and a space ends it, except inside `inside`: a folder path the
 * list itself put there (`My Files/`).
 */
export function atQuery(draft: string, caret: number, inside = ''): AtQuery | null {
  const text = draft.slice(0, caret);
  for (let at = text.lastIndexOf('@'); at >= 0; at = at ? text.lastIndexOf('@', at - 1) : -1) {
    if (at > 0 && !/\s/.test(text[at - 1])) continue;
    const query = text.slice(at + 1);
    const typed = inside && query.startsWith(inside) ? query.slice(inside.length) : query;
    // A link is a mention already made.
    if (/\s|\[@/.test(typed)) return null;
    const rest = draft.slice(caret).search(/\s|\[@/);
    return { start: at, end: rest < 0 ? draft.length : caret + rest, query };
  }
  return null;
}

/** The draft without the `@…`, and only one space where it was. */
export function withoutAt(draft: string, at: AtQuery): string {
  const before = draft.slice(0, at.start);
  const after = draft.slice(at.end);
  return before + (/(^|\s)$/.test(before) && after.startsWith(' ') ? after.slice(1) : after);
}

/** The last part of a path (or an agent chip's name); a folder picked with `@` ends in `/` and keeps it. */
export function baseName(path: string): string {
  const name = path.split('/').filter(Boolean).pop();
  return name ? name + (path.endsWith('/') ? '/' : '') : path;
}

/** Each path's chip name: its last part, with the folder it is in when two would read the same. */
export function chipNames(paths: string[]): Record<string, string> {
  const count = new Map<string, number>();
  for (const p of paths) count.set(baseName(p), (count.get(baseName(p)) ?? 0) + 1);
  return Object.fromEntries(
    paths.map((p) => {
      if (chipAgent(p)) return [p, baseName(p)];
      const parent = p.split('/').filter(Boolean).at(-2);
      return [p, count.get(baseName(p))! > 1 && parent ? `${parent}/${baseName(p)}` : baseName(p)];
    }),
  );
}
