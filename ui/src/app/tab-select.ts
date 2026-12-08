/** Which tabs a "close" menu entry removes, relative to the tab it was opened on. */
export type CloseScope = 'left' | 'right' | 'others';

/** Ids in `order` that `scope` removes around `anchor` (all of `anchors` count as kept for 'others'). */
export function closeTargets(order: string[], anchors: string[], scope: CloseScope): string[] {
  if (scope === 'others') return order.filter((id) => !anchors.includes(id));
  const i = order.indexOf(anchors[0] ?? '');
  if (i < 0) return [];
  return scope === 'left' ? order.slice(0, i) : order.slice(i + 1);
}

/** Ids from `a` to `b` inclusive, in strip order; just `b` when `a` is unknown. */
export function rangeIds(order: string[], a: string | null, b: string): string[] {
  const i = a === null ? -1 : order.indexOf(a);
  const j = order.indexOf(b);
  if (j < 0) return [];
  if (i < 0) return [b];
  return order.slice(Math.min(i, j), Math.max(i, j) + 1);
}

/** `set` with `id` added, or removed if present. */
export function toggled(set: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(set);
  if (!next.delete(id)) next.add(id);
  return next;
}
