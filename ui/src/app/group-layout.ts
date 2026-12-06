import { GroupDto, LayoutNode } from './api.service';

/** Where a dragged tab lands on a target tab's cell. */
export type DropZone = 'left' | 'right' | 'top' | 'bottom' | 'center';

/** Most tabs one group can show side by side. */
export const MAX_CELLS = 4;

const EDGE = 0.25;
const MIN_RATIO = 0.1;
const MAX_RATIO = 0.9;

/**
 * Zone under (x, y) in rect. Each side's outer 25% is an edge zone; the nearest
 * edge wins in a corner; everything else is center.
 */
export function dropZone(
  rect: { left: number; top: number; width: number; height: number },
  x: number,
  y: number,
): DropZone {
  if (!(rect.width > 0) || !(rect.height > 0)) return 'center';
  const fx = (x - rect.left) / rect.width;
  const fy = (y - rect.top) / rect.height;
  const candidates: [DropZone, number][] = [];
  if (fx < EDGE) candidates.push(['left', fx]);
  if (1 - fx < EDGE) candidates.push(['right', 1 - fx]);
  if (fy < EDGE) candidates.push(['top', fy]);
  if (1 - fy < EDGE) candidates.push(['bottom', 1 - fy]);
  if (candidates.length === 0) return 'center';
  candidates.sort((p, q) => p[1] - q[1]);
  return candidates[0][0];
}

/** Agent ids in a layout tree, left to right, top to bottom. */
export function leaves(tree: LayoutNode): string[] {
  return tree.type === 'leaf' ? [tree.agentId] : [...leaves(tree.a), ...leaves(tree.b)];
}

/** The group holding agentId, or null when it is solo. */
export function groupOf(groups: GroupDto[], agentId: string): GroupDto | null {
  return groups.find((g) => leaves(g.tree).includes(agentId)) ?? null;
}

export function newGroupId(): string {
  return `grp-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

/** Two cells side by side or stacked, drag placed on the zone's side of target. */
function pair(zone: DropZone, drag: string, target: string): LayoutNode {
  const d: LayoutNode = { type: 'leaf', agentId: drag };
  const t: LayoutNode = { type: 'leaf', agentId: target };
  switch (zone) {
    case 'right':
      return { type: 'split', dir: 'row', ratio: 0.5, a: t, b: d };
    case 'top':
      return { type: 'split', dir: 'col', ratio: 0.5, a: d, b: t };
    case 'bottom':
      return { type: 'split', dir: 'col', ratio: 0.5, a: t, b: d };
    default:
      // left, and center on a solo target: drag goes on the left.
      return { type: 'split', dir: 'row', ratio: 0.5, a: d, b: t };
  }
}

/** Replace the leaf for agentId with node. Returns the tree unchanged if absent. */
function replaceLeaf(tree: LayoutNode, agentId: string, node: LayoutNode): LayoutNode {
  if (tree.type === 'leaf') return tree.agentId === agentId ? node : tree;
  return { ...tree, a: replaceLeaf(tree.a, agentId, node), b: replaceLeaf(tree.b, agentId, node) };
}

/** Swap two leaf ids in place. */
function swapLeaves(tree: LayoutNode, x: string, y: string): LayoutNode {
  if (tree.type === 'leaf') {
    if (tree.agentId === x) return { type: 'leaf', agentId: y };
    if (tree.agentId === y) return { type: 'leaf', agentId: x };
    return tree;
  }
  return { ...tree, a: swapLeaves(tree.a, x, y), b: swapLeaves(tree.b, x, y) };
}

/** Remove a leaf; its sibling takes the parent's place. Null when the tree empties. */
function removeLeaf(tree: LayoutNode, agentId: string): LayoutNode | null {
  if (tree.type === 'leaf') return tree.agentId === agentId ? null : tree;
  const a = removeLeaf(tree.a, agentId);
  const b = removeLeaf(tree.b, agentId);
  if (a === null) return b;
  if (b === null) return a;
  return { ...tree, a, b };
}

/**
 * Drop agent `drag` onto `target`. Returns the new groups, or null when refused:
 * self-drop, a non-top-level tab, or a result that would exceed MAX_CELLS.
 */
export function applyDrop(
  groups: GroupDto[],
  drag: string,
  target: { agentId: string; zone: DropZone },
  topLevel: (id: string) => boolean,
): GroupDto[] | null {
  const t = target.agentId;
  if (drag === t || !topLevel(drag) || !topLevel(t)) return null;

  // Center on a tab in a group: exchange the two tabs' cells. Each tab is in at
  // most one group, so renaming the leaf in every tree swaps both cells; a
  // displaced tab leaves the group and the group keeps its size.
  if (target.zone === 'center' && groupOf(groups, t)) {
    return groups.map((g) => ({ ...g, tree: swapLeaves(g.tree, drag, t) }));
  }

  const dragGroup = groupOf(groups, drag);
  const targetGroup = groupOf(groups, t);

  // A group member dropped on a solo tab pulls that tab into its group, next to
  // the member's cell (center puts the tab to the right).
  if (dragGroup && !targetGroup) {
    const zone = target.zone === 'center' ? 'right' : target.zone;
    const next = groups.map((g) =>
      g.id === dragGroup.id ? { ...g, tree: replaceLeaf(g.tree, drag, pair(zone, t, drag)) } : g,
    );
    return next.some((g) => leaves(g.tree).length > MAX_CELLS) ? null : next;
  }

  // Re-arranging inside one group keeps its id (it may briefly hold one cell).
  if (dragGroup && targetGroup && dragGroup.id === targetGroup.id) {
    const rest = removeLeaf(dragGroup.tree, drag)!;
    return groups.map((g) =>
      g.id === dragGroup.id
        ? { ...g, tree: replaceLeaf(rest, t, pair(target.zone, drag, t)) }
        : g,
    );
  }

  // Everything else: take drag out of its group, then place it next to target.
  const without = removeFromGroups(groups, drag);
  const liveTarget = groupOf(without, t);
  const next: GroupDto[] = liveTarget
    ? without.map((g) =>
        g.id === liveTarget.id
          ? { ...g, tree: replaceLeaf(g.tree, t, pair(target.zone, drag, t)) }
          : g,
      )
    : [...without, { id: newGroupId(), tree: pair(target.zone, drag, t) }];
  if (next.some((g) => leaves(g.tree).length > MAX_CELLS)) return null;
  return next;
}

/** Take agentId out of its group. Groups left with fewer than 2 tabs dissolve. */
export function removeFromGroups(groups: GroupDto[], agentId: string): GroupDto[] {
  const out: GroupDto[] = [];
  for (const g of groups) {
    if (!leaves(g.tree).includes(agentId)) {
      out.push(g);
      continue;
    }
    const tree = removeLeaf(g.tree, agentId);
    if (tree && leaves(tree).length >= 2) out.push({ ...g, tree });
  }
  return out;
}

/** Set the split ratio at path (a/b steps from root), clamped to 0.1..0.9. */
export function setRatio(tree: LayoutNode, path: ('a' | 'b')[], ratio: number): LayoutNode {
  const clamped = Math.min(MAX_RATIO, Math.max(MIN_RATIO, ratio));
  const at = (node: LayoutNode, steps: ('a' | 'b')[]): LayoutNode => {
    if (node.type === 'leaf') return node;
    if (steps.length === 0) return { ...node, ratio: clamped };
    const [head, ...rest] = steps;
    return head === 'a'
      ? { ...node, a: at(node.a, rest) }
      : { ...node, b: at(node.b, rest) };
  };
  return at(tree, path);
}

/**
 * The leaf to focus after agentId closes: the sibling's leaf nearest agentId
 * (first leaf if agentId is the first child, last leaf if it is the second).
 */
export function neighbour(tree: LayoutNode, agentId: string): string | null {
  if (tree.type === 'leaf') return null;
  const edgeLeaf = (node: LayoutNode, first: boolean): string => {
    const ids = leaves(node);
    return first ? ids[0] : ids[ids.length - 1];
  };
  if (tree.a.type === 'leaf' && tree.a.agentId === agentId) return edgeLeaf(tree.b, true);
  if (tree.b.type === 'leaf' && tree.b.agentId === agentId) return edgeLeaf(tree.a, false);
  return neighbour(tree.a, agentId) ?? neighbour(tree.b, agentId);
}

/** One cell of a group's layout, in a w×h box: where to draw it in a tiny preview. */
export interface GlyphCell {
  agentId: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * A layout tree's cells laid out in a w×h box, `gap` apart, each split at its
 * own ratio. Draws the shape of a split group on its tab.
 */
export function glyphCells(tree: LayoutNode, w: number, h: number, gap = 1, x = 0, y = 0): GlyphCell[] {
  if (tree.type === 'leaf') return [{ agentId: tree.agentId, x, y, w, h }];
  if (tree.dir === 'row') {
    const aw = Math.max(0, (w - gap) * tree.ratio);
    return [...glyphCells(tree.a, aw, h, gap, x, y), ...glyphCells(tree.b, w - gap - aw, h, gap, x + aw + gap, y)];
  }
  const ah = Math.max(0, (h - gap) * tree.ratio);
  return [...glyphCells(tree.a, w, ah, gap, x, y), ...glyphCells(tree.b, w, h - gap - ah, gap, x, y + ah + gap)];
}
