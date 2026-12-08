import { closeTargets, rangeIds, toggled } from './tab-select';

const order = ['a', 'b', 'c', 'd', 'e'];

describe('tab-select', () => {
  it('closeTargets left/right/others', () => {
    expect(closeTargets(order, ['c'], 'left')).toEqual(['a', 'b']);
    expect(closeTargets(order, ['c'], 'right')).toEqual(['d', 'e']);
    expect(closeTargets(order, ['c'], 'others')).toEqual(['a', 'b', 'd', 'e']);
    expect(closeTargets(order, ['b', 'd'], 'others')).toEqual(['a', 'c', 'e']);
  });

  it('closeTargets is empty at the ends and for an unknown tab', () => {
    expect(closeTargets(order, ['a'], 'left')).toEqual([]);
    expect(closeTargets(order, ['e'], 'right')).toEqual([]);
    expect(closeTargets(order, ['z'], 'left')).toEqual([]);
    expect(closeTargets(['a'], ['a'], 'others')).toEqual([]);
  });

  it('rangeIds spans either direction, inclusive', () => {
    expect(rangeIds(order, 'b', 'd')).toEqual(['b', 'c', 'd']);
    expect(rangeIds(order, 'd', 'b')).toEqual(['b', 'c', 'd']);
    expect(rangeIds(order, null, 'c')).toEqual(['c']);
    expect(rangeIds(order, 'z', 'c')).toEqual(['c']);
    expect(rangeIds(order, 'a', 'z')).toEqual([]);
  });

  it('toggled adds and removes without mutating', () => {
    const s = new Set(['a']);
    expect([...toggled(s, 'b')]).toEqual(['a', 'b']);
    expect([...toggled(s, 'a')]).toEqual([]);
    expect([...s]).toEqual(['a']);
  });
});
