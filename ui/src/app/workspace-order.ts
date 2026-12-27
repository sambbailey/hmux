import { WorkspaceDto } from './api.service';

type Ws = Pick<WorkspaceDto, 'id' | 'connectionId' | 'isHome'>;

/** The workspaces `id` can trade places with: the same machine's, in order, without its Home (always first). */
export function movable<T extends Ws>(list: T[], id: string): T[] {
  const ws = list.find((w) => w.id === id);
  if (!ws || ws.isHome) return [];
  return list.filter((w) => !w.isHome && (w.connectionId ?? null) === (ws.connectionId ?? null));
}

/**
 * Every id of `id`'s machine once `id` sits at `to` among its movable
 * workspaces, or null when nothing would change. Each machine keeps its own
 * order, so a reorder never names another machine's workspaces.
 */
export function movedTo(list: Ws[], id: string, to: number): string[] | null {
  const ids = movable(list, id).map((w) => w.id);
  const from = ids.indexOf(id);
  if (from < 0 || to < 0 || to >= ids.length || to === from) return null;
  ids.splice(from, 1);
  ids.splice(to, 0, id);
  const machine = list.find((w) => w.id === id)!.connectionId ?? null;
  const home = list.filter((w) => w.isHome && (w.connectionId ?? null) === machine).map((w) => w.id);
  return [...home, ...ids];
}

/** `movedTo` one place up (-1) or down (1). */
export function movedBy(list: Ws[], id: string, step: -1 | 1): string[] | null {
  return movedTo(list, id, movable(list, id).findIndex((w) => w.id === id) + step);
}

/** `list` with the workspaces named in `ids` in that order; all others keep their places. */
export function applyOrder<T extends { id: string }>(list: T[], ids: string[]): T[] {
  const named = new Set(ids);
  const byId = new Map(list.map((w) => [w.id, w]));
  const next = ids.filter((id) => byId.has(id)).map((id) => byId.get(id)!);
  return list.map((w) => (named.has(w.id) ? next.shift()! : w));
}
