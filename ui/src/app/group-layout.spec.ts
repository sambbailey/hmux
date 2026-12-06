import { GroupDto, LayoutNode } from './api.service';
import {
  MAX_CELLS,
  applyDrop,
  dropZone,
  glyphCells,
  groupOf,
  leaves,
  neighbour,
  newGroupId,
  removeFromGroups,
  setRatio,
} from './group-layout';

const leaf = (agentId: string): LayoutNode => ({ type: 'leaf', agentId });
const split = (
  dir: 'row' | 'col',
  a: LayoutNode,
  b: LayoutNode,
  ratio = 0.5,
): LayoutNode => ({ type: 'split', dir, ratio, a, b });
const group = (id: string, tree: LayoutNode): GroupDto => ({ id, tree });
const pair = (id: string, a: string, b: string): GroupDto =>
  group(id, split('row', leaf(a), leaf(b)));
const all = () => true;

describe('group layout', () => {
  describe('dropZone', () => {
    const rect = { left: 0, top: 0, width: 100, height: 100 };

    it('a zero-size rect does not throw and gives center', () => {
      const zero = { left: 10, top: 10, width: 0, height: 0 };
      expect(dropZone(zero, 10, 10)).toBe('center');
      expect(dropZone(zero, 50, 50)).toBe('center');
    });

    it('outer 25% band on each side is an edge zone', () => {
      expect(dropZone(rect, 10, 50)).toBe('left');
      expect(dropZone(rect, 90, 50)).toBe('right');
      expect(dropZone(rect, 50, 10)).toBe('top');
      expect(dropZone(rect, 50, 90)).toBe('bottom');
    });

    it('the middle is center; the 25% boundary itself is not an edge', () => {
      expect(dropZone(rect, 50, 50)).toBe('center');
      expect(dropZone(rect, 26, 50)).toBe('center');
      expect(dropZone(rect, 24, 50)).toBe('left');
    });

    it('in a corner the nearest edge wins', () => {
      expect(dropZone(rect, 5, 20)).toBe('left');
      expect(dropZone(rect, 20, 5)).toBe('top');
      expect(dropZone(rect, 95, 80)).toBe('right');
    });

    it('measures from the rect origin, not the page', () => {
      const offset = { left: 100, top: 200, width: 200, height: 100 };
      expect(dropZone(offset, 110, 250)).toBe('left');
      expect(dropZone(offset, 200, 250)).toBe('center');
    });
  });

  it('leaves lists agents in order', () => {
    const tree = split('row', leaf('a'), split('col', leaf('b'), leaf('c')));
    expect(leaves(tree)).toEqual(['a', 'b', 'c']);
  });

  it('groupOf finds the group holding an agent, or null', () => {
    const groups = [pair('g1', 'a', 'b'), pair('g2', 'c', 'd')];
    expect(groupOf(groups, 'c')?.id).toBe('g2');
    expect(groupOf(groups, 'z')).toBeNull();
  });

  it('MAX_CELLS is 4', () => {
    expect(MAX_CELLS).toBe(4);
  });

  it('newGroupId returns distinct ids', () => {
    expect(newGroupId()).not.toBe(newGroupId());
  });

  describe('applyDrop', () => {
    it('solo onto solo, right edge: row with target left, drag right', () => {
      const result = applyDrop([], 'drag', { agentId: 'target', zone: 'right' }, all);
      expect(result).not.toBeNull();
      expect(result!.length).toBe(1);
      expect(result![0].tree).toEqual(split('row', leaf('target'), leaf('drag')));
    });

    it('solo onto solo, left edge reverses the order', () => {
      const result = applyDrop([], 'drag', { agentId: 'target', zone: 'left' }, all);
      expect(result![0].tree).toEqual(split('row', leaf('drag'), leaf('target')));
    });

    it('solo onto solo, top edge gives a col split', () => {
      const result = applyDrop([], 'drag', { agentId: 'target', zone: 'top' }, all);
      expect(result![0].tree).toEqual(split('col', leaf('drag'), leaf('target')));
    });

    it('solo onto solo, bottom edge gives a col split with drag below', () => {
      const result = applyDrop([], 'drag', { agentId: 'target', zone: 'bottom' }, all);
      expect(result![0].tree).toEqual(split('col', leaf('target'), leaf('drag')));
    });

    it('solo onto solo, center puts drag on the left', () => {
      const result = applyDrop([], 'drag', { agentId: 'target', zone: 'center' }, all);
      expect(result![0].tree).toEqual(split('row', leaf('drag'), leaf('target')));
    });

    it('edge on a cell in a 3-leaf group splits only that leaf', () => {
      const groups = [
        group('g', split('row', leaf('a'), split('col', leaf('b'), leaf('c')))),
      ];
      const result = applyDrop(groups, 'x', { agentId: 'c', zone: 'right' }, all);
      expect(result!.length).toBe(1);
      expect(result![0].tree).toEqual(
        split('row', leaf('a'), split('col', leaf('b'), split('row', leaf('c'), leaf('x')))),
      );
    });

    it('center swaps drag and target within one group', () => {
      const groups = [group('g', split('row', leaf('a'), split('col', leaf('b'), leaf('c'))))];
      const result = applyDrop(groups, 'c', { agentId: 'a', zone: 'center' }, all);
      expect(leaves(result![0].tree)).toEqual(['c', 'b', 'a']);
    });

    it('center swap with a solo tab displaces the target out of the group', () => {
      const groups = [pair('g', 'a', 'b')];
      const result = applyDrop(groups, 'c', { agentId: 'b', zone: 'center' }, all);
      expect(result!.length).toBe(1);
      expect(leaves(result![0].tree)).toEqual(['a', 'c']);
      expect(groupOf(result!, 'b')).toBeNull();
    });

    it('center swap across groups exchanges the two cells', () => {
      const groups = [pair('g1', 'a', 'b'), pair('g2', 'c', 'd')];
      const result = applyDrop(groups, 'c', { agentId: 'a', zone: 'center' }, all);
      expect(result!.map((g) => leaves(g.tree))).toEqual([
        ['c', 'b'],
        ['a', 'd'],
      ]);
    });

    it('a drag from another group moves: source prunes and dissolves at 1', () => {
      const groups = [pair('g1', 'a', 'b'), pair('g2', 'c', 'd')];
      const result = applyDrop(groups, 'a', { agentId: 'c', zone: 'right' }, all);
      expect(result).not.toBeNull();
      expect(result!.length).toBe(1);
      expect(leaves(result![0].tree)).toEqual(['c', 'a', 'd']);
      expect(groupOf(result!, 'b')).toBeNull();
    });

    it('a drag out of a 3-leaf group leaves a 2-leaf source group', () => {
      const groups = [
        group('g1', split('row', leaf('a'), split('col', leaf('b'), leaf('x')))),
        pair('g2', 'c', 'd'),
      ];
      const result = applyDrop(groups, 'x', { agentId: 'c', zone: 'top' }, all);
      expect(result!.length).toBe(2);
      expect(leaves(result![0].tree)).toEqual(['a', 'b']);
      expect(leaves(result![1].tree)).toEqual(['x', 'c', 'd']);
    });

    it('refuses a 5th leaf with null', () => {
      const four = group(
        'g',
        split('row', split('col', leaf('a'), leaf('b')), split('col', leaf('c'), leaf('d'))),
      );
      expect(applyDrop([four], 'e', { agentId: 'a', zone: 'right' }, all)).toBeNull();
    });

    it('a 4-leaf group still accepts a swap (count unchanged)', () => {
      const four = group(
        'g',
        split('row', split('col', leaf('a'), leaf('b')), split('col', leaf('c'), leaf('d'))),
      );
      const solo = applyDrop([four], 'e', { agentId: 'a', zone: 'center' }, all);
      expect(solo).not.toBeNull();
      expect(leaves(solo![0].tree)).toEqual(['e', 'b', 'c', 'd']);
      expect(groupOf(solo!, 'a')).toBeNull();
      const swapped = applyDrop([four], 'd', { agentId: 'a', zone: 'center' }, all);
      expect(leaves(swapped![0].tree)).toEqual(['d', 'b', 'c', 'a']);
    });

    it('member dragged onto a solo tab, right edge: solo joins the group', () => {
      const groups = [pair('g', 'a', 'b')];
      const result = applyDrop(groups, 'a', { agentId: 's', zone: 'right' }, all);
      expect(result!.length).toBe(1);
      expect(result![0].id).toBe('g');
      expect(result![0].tree).toEqual(split('row', split('row', leaf('a'), leaf('s')), leaf('b')));
    });

    it('member dragged onto a solo tab, left edge: solo joins on the left', () => {
      const groups = [pair('g', 'a', 'b')];
      const result = applyDrop(groups, 'b', { agentId: 's', zone: 'left' }, all);
      expect(result![0].id).toBe('g');
      expect(leaves(result![0].tree)).toEqual(['a', 's', 'b']);
    });

    it('member onto a solo tab, center: solo goes right of the drag cell', () => {
      const groups = [pair('g', 'a', 'b')];
      const result = applyDrop(groups, 'a', { agentId: 's', zone: 'center' }, all);
      expect(result![0].id).toBe('g');
      expect(result![0].tree).toEqual(split('row', split('row', leaf('a'), leaf('s')), leaf('b')));
    });

    it('member of a 4-leaf group onto a solo tab is refused', () => {
      const four = group(
        'g',
        split('row', split('col', leaf('a'), leaf('b')), split('col', leaf('c'), leaf('d'))),
      );
      expect(applyDrop([four], 'a', { agentId: 's', zone: 'right' }, all)).toBeNull();
    });

    it('same-group edge drop rearranges and keeps the group id and leaves', () => {
      const groups = [group('g', split('row', leaf('a'), split('col', leaf('b'), leaf('c'))))];
      const result = applyDrop(groups, 'a', { agentId: 'c', zone: 'bottom' }, all);
      expect(result!.length).toBe(1);
      expect(result![0].id).toBe('g');
      expect([...leaves(result![0].tree)].sort()).toEqual(['a', 'b', 'c']);
    });

    it('same-group edge drop in a pair keeps the group id', () => {
      const result = applyDrop([pair('g', 'a', 'b')], 'a', { agentId: 'b', zone: 'top' }, all);
      expect(result!.length).toBe(1);
      expect(result![0].id).toBe('g');
      expect(result![0].tree).toEqual(split('col', leaf('a'), leaf('b')));
    });

    it('cross-group move into a 3-leaf group reaches 4 and dissolves the source', () => {
      const three = group('g2', split('row', leaf('c'), split('col', leaf('d'), leaf('e'))));
      const result = applyDrop([pair('g1', 'a', 'b'), three], 'a', { agentId: 'c', zone: 'right' }, all);
      expect(result!.length).toBe(1);
      expect(result![0].id).toBe('g2');
      expect(leaves(result![0].tree).length).toBe(4);
      expect(groupOf(result!, 'b')).toBeNull();
    });

    it('refuses a self-drop with null', () => {
      expect(applyDrop([pair('g', 'a', 'b')], 'a', { agentId: 'a', zone: 'center' }, all)).toBeNull();
      expect(applyDrop([], 'a', { agentId: 'a', zone: 'right' }, all)).toBeNull();
    });

    it('refuses when either tab is not top-level', () => {
      const topLevel = (id: string) => id !== 'sub';
      expect(applyDrop([], 'sub', { agentId: 'a', zone: 'right' }, topLevel)).toBeNull();
      expect(applyDrop([], 'a', { agentId: 'sub', zone: 'right' }, topLevel)).toBeNull();
    });

    it('does not mutate its input', () => {
      const groups = [pair('g1', 'a', 'b'), pair('g2', 'c', 'd')];
      const snapshot = JSON.parse(JSON.stringify(groups));
      applyDrop(groups, 'a', { agentId: 'c', zone: 'right' }, all);
      expect(groups).toEqual(snapshot);
    });
  });

  describe('removeFromGroups', () => {
    it('dissolves a pair when one tab leaves', () => {
      expect(removeFromGroups([pair('g', 'a', 'b')], 'a')).toEqual([]);
    });

    it('collapses a 3-leaf group to 2 and keeps the rest', () => {
      const groups = [
        group('g', split('row', leaf('a'), split('col', leaf('b'), leaf('c')))),
      ];
      const result = removeFromGroups(groups, 'b');
      expect(result.length).toBe(1);
      expect(leaves(result[0].tree)).toEqual(['a', 'c']);
      expect(result[0].id).toBe('g');
    });

    it('leaves groups without the agent untouched', () => {
      const groups = [pair('g1', 'a', 'b'), pair('g2', 'c', 'd')];
      expect(removeFromGroups(groups, 'z')).toEqual(groups);
    });

    it('does not mutate its input', () => {
      const groups = [pair('g', 'a', 'b')];
      const snapshot = JSON.parse(JSON.stringify(groups));
      removeFromGroups(groups, 'a');
      expect(groups).toEqual(snapshot);
    });
  });

  describe('setRatio', () => {
    const root = split('row', leaf('a'), split('col', leaf('b'), leaf('c')), 0.5);

    it('sets the ratio at the root with an empty path', () => {
      const next = setRatio(root, [], 0.3) as Extract<LayoutNode, { type: 'split' }>;
      expect(next.ratio).toBe(0.3);
    });

    it('sets the ratio of a nested split along the path', () => {
      const next = setRatio(root, ['b'], 0.7) as Extract<LayoutNode, { type: 'split' }>;
      expect(next.ratio).toBe(0.5);
      expect((next.b as Extract<LayoutNode, { type: 'split' }>).ratio).toBe(0.7);
    });

    it('clamps to 0.1..0.9', () => {
      expect((setRatio(root, [], 0.01) as Extract<LayoutNode, { type: 'split' }>).ratio).toBe(0.1);
      expect((setRatio(root, [], 0.99) as Extract<LayoutNode, { type: 'split' }>).ratio).toBe(0.9);
    });

    it('does not mutate its input', () => {
      const snapshot = JSON.parse(JSON.stringify(root));
      setRatio(root, ['b'], 0.2);
      expect(root).toEqual(snapshot);
    });
  });

  describe('neighbour', () => {
    it('returns the sibling leaf of a pair, either way round', () => {
      const tree = split('row', leaf('a'), leaf('b'));
      expect(neighbour(tree, 'a')).toBe('b');
      expect(neighbour(tree, 'b')).toBe('a');
    });

    it('picks the sibling subtree leaf nearest the closed one', () => {
      const tree = split('row', leaf('a'), split('col', leaf('b'), leaf('c')));
      expect(neighbour(tree, 'a')).toBe('b');
      expect(neighbour(tree, 'c')).toBe('b');
      expect(neighbour(tree, 'b')).toBe('c');
    });

    it('returns null for an agent not in the tree', () => {
      expect(neighbour(split('row', leaf('a'), leaf('b')), 'z')).toBeNull();
    });
  });
});

describe('glyphCells', () => {
  const leaf = (agentId: string) => ({ type: 'leaf' as const, agentId });
  it('splits a row at its ratio, a gap apart', () => {
    const cells = glyphCells({ type: 'split', dir: 'row', ratio: 0.5, a: leaf('a'), b: leaf('b') }, 11, 7);
    expect(cells).toEqual([
      { agentId: 'a', x: 0, y: 0, w: 5, h: 7 },
      { agentId: 'b', x: 6, y: 0, w: 5, h: 7 },
    ]);
  });
  it('nests a column inside a row', () => {
    const tree = { type: 'split' as const, dir: 'row' as const, ratio: 0.5, a: leaf('a'), b: { type: 'split' as const, dir: 'col' as const, ratio: 0.5, a: leaf('b'), b: leaf('c') } };
    const cells = glyphCells(tree, 11, 7);
    expect(cells.map((c) => c.agentId)).toEqual(['a', 'b', 'c']);
    expect(cells[1]).toEqual({ agentId: 'b', x: 6, y: 0, w: 5, h: 3 });
    expect(cells[2]).toEqual({ agentId: 'c', x: 6, y: 4, w: 5, h: 3 });
  });
  it('a single leaf fills the box', () => {
    expect(glyphCells(leaf('a'), 10, 7)).toEqual([{ agentId: 'a', x: 0, y: 0, w: 10, h: 7 }]);
  });
});
