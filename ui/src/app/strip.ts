import { GroupDto, LayoutNode, TabDto, isSim } from './api.service';
import { applyDrop, DropZone, groupOf, leaves, removeFromGroups } from './group-layout';
import { DragTarget } from './tab-drag';

/** Terminal, command and simulator tabs only. By `kind`: Claude started in a terminal must not move it. */
export function isTerminalItem(item: StripItem): boolean {
  return item.members.every((m) => m.a.kind === 'shell' || isSim(m.a));
}

/** One entry of the tab strip: a solo tab, or a split group's tabs together. */
export interface StripItem {
  key: string;
  grouped: boolean;
  tree?: LayoutNode;
  /** `i` is the displayed position (what ⌘N and the tab list number), not the list index. */
  members: { a: TabDto; i: number }[];
}

/**
 * Strip order: a group's members sit together (in layout order) where its
 * first member is; solo tabs stay put. A group with under two live top-level
 * members shows as plain tabs. `terminalsLast` (the sidebar) moves terminal
 * items after all others.
 */
export function stripItems(tops: TabDto[], groups: GroupDto[], terminalsLast = false): StripItem[] {
  const out: StripItem[] = [];
  const seen = new Set<string>();
  tops.forEach((a) => {
    if (seen.has(a.id)) return;
    const g = groupOf(groups, a.id);
    const members = g
      ? leaves(g.tree).flatMap((id) => {
          const t = tops.find((x) => x.id === id);
          return t ? [{ a: t, i: -1 }] : [];
        })
      : [];
    if (g && members.length >= 2) {
      members.forEach((m) => seen.add(m.a.id));
      out.push({ key: g.id, grouped: true, tree: g.tree, members });
    } else {
      seen.add(a.id);
      out.push({ key: a.id, grouped: false, members: [{ a, i: -1 }] });
    }
  });
  const items = terminalsLast ? [...out.filter((i) => !isTerminalItem(i)), ...out.filter(isTerminalItem)] : out;
  items.flatMap((i) => i.members).forEach((m, i) => (m.i = i));
  return items;
}

export interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Where a tab dropped on `zone` of a cell would land: that half of the cell (all of it for center). */
export function dropRect(r: Rect, zone: DropZone): Rect {
  const half = (n: number) => n / 2;
  switch (zone) {
    case 'left': return { left: r.left, top: r.top, width: half(r.width), height: r.height };
    case 'right': return { left: r.left + half(r.width), top: r.top, width: half(r.width), height: r.height };
    case 'top': return { left: r.left, top: r.top, width: r.width, height: half(r.height) };
    case 'bottom': return { left: r.left, top: r.top + half(r.height), width: r.width, height: half(r.height) };
    default: return { left: r.left, top: r.top, width: r.width, height: r.height };
  }
}

/**
 * The groups after top-level tab `dragId` is released over `target`, or null
 * when the drop changes nothing or is refused. `tops` are the top-level tabs.
 */
export function groupsAfterDrop(tops: TabDto[], groups: GroupDto[], dragId: string, target: DragTarget): GroupDto[] | null {
  // Same rule as the backend: an agent with a parent or reviewee is never a group member.
  const topLevel = (id: string) => tops.some((t) => t.id === id && (isSim(t) || (!t.parentId && !t.reviewOf)));
  if (!topLevel(dragId)) return null;
  if (target.kind === 'cell') return applyDrop(groups, dragId, { agentId: target.agentId, zone: target.zone }, topLevel);
  // A solo tab pairs with the dragged one; a grouped tab takes it in beside it.
  if (target.kind === 'tab') return applyDrop(groups, dragId, { agentId: target.agentId, zone: groupOf(groups, target.agentId) ? 'right' : 'center' }, topLevel);
  if (target.kind === 'strip' && groupOf(groups, dragId)) return removeFromGroups(groups, dragId);
  return null;
}
