import { laneColor, layoutGraph, reachable } from './git-graph';

const n = (hash: string, ...parents: string[]) => ({ hash, parents });

describe('layoutGraph', () => {
  it('keeps a straight history in one lane', () => {
    const { rows, lanes } = layoutGraph([n('c', 'b'), n('b', 'a'), n('a')]);
    expect(rows.map((r) => r.lane)).toEqual([0, 0, 0]);
    expect(lanes).toBe(1);
    // The tip has no line above it; the root none below.
    expect(rows[0].segs.filter((s) => s.half === 'top')).toEqual([]);
    expect(rows[2].segs.filter((s) => s.half === 'bottom')).toEqual([]);
  });

  it('puts a branch in its own lane that folds back into its fork point', () => {
    // master: m2 -> m1 -> base ; branch: t1 -> base
    const { rows } = layoutGraph([n('t1', 'base'), n('m2', 'm1'), n('m1', 'base'), n('base')], 'm2');
    const lane = Object.fromEntries(rows.map((r) => [r.hash, r.lane]));
    expect(lane['m2']).toBe(0);
    expect(lane['t1']).toBe(1);
    expect(lane['base']).toBe(0);
    const base = rows.find((r) => r.hash === 'base')!;
    expect(base.segs).toContainEqual({ half: 'top', from: 1, to: 0, color: rows.find((r) => r.hash === 't1')!.color });
    expect(rows.find((r) => r.hash === 't1')!.tip).toBe('t1');
  });

  it('draws a merge from the merge commit out to the second parent lane', () => {
    // m3 merges t1 into master.
    const { rows } = layoutGraph([n('m3', 'm2', 't1'), n('t1', 'base'), n('m2', 'base'), n('base')], 'm3');
    const m3 = rows[0];
    expect(m3.lane).toBe(0);
    expect(m3.segs).toContainEqual(expect.objectContaining({ half: 'bottom', from: 0, to: 1 }));
    expect(rows[1].lane).toBe(1);
    // The merged branch's lane starts at the merge, so it has no straight line through the merge row.
    expect(m3.segs.filter((s) => s.half === 'bottom' && s.from === 1 && s.to === 1)).toEqual([]);
  });

  it('gives the main branch color 0 and others new colors', () => {
    const { rows } = layoutGraph([n('t1', 'base'), n('m', 'base'), n('base')], 'm');
    expect(rows.find((r) => r.hash === 'm')!.color).toBe(0);
    expect(rows.find((r) => r.hash === 't1')!.color).not.toBe(0);
  });

  it('ignores a main tip that is not listed', () => {
    const { rows } = layoutGraph([n('a')], 'zzz');
    expect(rows[0].lane).toBe(0);
  });
});

describe('reachable / laneColor', () => {
  it('walks parents within the list', () => {
    const cs = [n('t1', 'base'), n('m', 'base'), n('base')];
    expect([...reachable(cs, 't1')].sort()).toEqual(['base', 't1']);
  });
  it('keeps 0 neutral and cycles the rest', () => {
    expect(laneColor(0)).toBe('var(--text-2)');
    expect(laneColor(1)).toBe(laneColor(9));
  });
});
