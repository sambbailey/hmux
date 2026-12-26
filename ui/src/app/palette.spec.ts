import { filterPalette, fuzzyScore, PaletteItem } from './palette';

describe('fuzzyScore', () => {
  it('matches subsequences case-insensitively', () => {
    expect(fuzzyScore('nct', 'New Claude Code Terminal')).not.toBeNull();
    expect(fuzzyScore('NEW', 'new terminal')).not.toBeNull();
    expect(fuzzyScore('xyz', 'new terminal')).toBeNull();
    expect(fuzzyScore('', 'anything')).toBe(0);
  });
  it('ranks prefix and word starts above scattered hits', () => {
    expect(fuzzyScore('set', 'reset tabs')).toBeNull(); // must start at a word
    expect(fuzzyScore('set', 'Settings')!).toBeGreaterThan(fuzzyScore('set', 'big setup')!);
    expect(fuzzyScore('sr', 'sync-retry')!).toBeGreaterThan(fuzzyScore('sr', 'sorter')!);
  });
});

describe('filterPalette', () => {
  const item = (id: string, group: PaletteItem['group'], label: string, detail?: string): PaletteItem => ({
    id,
    group,
    label,
    detail,
    run: () => {},
  });
  const items = [
    item('act', 'Actions', 'New Terminal'),
    item('a1', 'Agents', 'sync-retry', 'Remux'),
    item('p1', 'Workspaces', 'Remux', '~/dev/remux'),
    item('a2', 'Agents', 'release notes', 'Remux'),
  ];

  it('keeps everything, grouped, for an empty query', () => {
    expect(filterPalette(items, '').map((i) => i.id)).toEqual(['a1', 'a2', 'p1', 'act']);
  });
  it('filters by label and detail', () => {
    expect(filterPalette(items, 'term').map((i) => i.id)).toEqual(['act']);
    expect(filterPalette(items, 'remux').map((i) => i.id).sort()).toEqual(['a1', 'a2', 'p1']);
  });
  it('orders by score within a group', () => {
    expect(filterPalette(items, 're').map((i) => i.id)).toEqual(['a2', 'a1', 'p1']);
  });
});
