import { applyOrder, movable, movedBy, movedTo } from './workspace-order';

const list = [
  { id: 'h', isHome: true },
  { id: 'a' },
  { id: 'b' },
  { id: 'c' },
  { id: 'rh', isHome: true, connectionId: 'r' },
  { id: 'x', connectionId: 'r' },
  { id: 'y', connectionId: 'r' },
];

describe('workspace order', () => {
  it('moves within one machine and names only its workspaces, Home first', () => {
    expect(movedTo(list, 'c', 0)).toEqual(['h', 'c', 'a', 'b']);
    expect(movedTo(list, 'a', 2)).toEqual(['h', 'b', 'c', 'a']);
    expect(movedBy(list, 'y', -1)).toEqual(['rh', 'y', 'x']);
  });

  it('refuses a move past an end, onto itself, of Home or of an unknown id', () => {
    expect(movedBy(list, 'a', -1)).toBeNull();
    expect(movedBy(list, 'c', 1)).toBeNull();
    expect(movedTo(list, 'b', 1)).toBeNull();
    expect(movedBy(list, 'h', 1)).toBeNull();
    expect(movedBy(list, 'nope', 1)).toBeNull();
    expect(movable(list, 'h')).toEqual([]);
  });

  it('applies an order to the named ones only, ignoring ids that are gone', () => {
    expect(applyOrder(list, ['rh', 'y', 'gone', 'x']).map((w) => w.id)).toEqual(['h', 'a', 'b', 'c', 'rh', 'y', 'x']);
    expect(applyOrder(list, ['h', 'c', 'a', 'b']).map((w) => w.id)).toEqual(['h', 'c', 'a', 'b', 'rh', 'x', 'y']);
  });
});
