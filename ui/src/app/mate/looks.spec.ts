import { GRIDS, LOOKS, lookOf } from './looks';

describe('looks', () => {
  it('are 10×10 drawings, no two the same', () => {
    for (const look of LOOKS) {
      expect(GRIDS[look], look).toHaveLength(10);
      for (const row of GRIDS[look]) expect(row, look).toMatch(/^[#.]{10}$/);
    }
    expect(new Set(LOOKS.map((l) => GRIDS[l].join())).size).toBe(LOOKS.length);
    expect(LOOKS.length).toBeGreaterThanOrEqual(100);
  });

  it('the one hmux picked, else always the same one for a name', () => {
    expect(lookOf({ name: 'ui', look: 'fox' })).toBe('fox');
    const byName = lookOf({ name: 'ui' });
    expect(LOOKS).toContain(byName);
    for (const look of [null, undefined, 'from-a-newer-hmux', 'toString']) expect(lookOf({ name: 'ui', look })).toBe(byName);
    expect(new Set(['ui', 'api', 'tests', 'docs'].map((name) => lookOf({ name }))).size).toBeGreaterThan(1);
  });
});
