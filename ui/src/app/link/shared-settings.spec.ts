import { OWN_KEYS, settingsDiff } from './shared-settings';

describe('settingsDiff', () => {
  it('lists what differs, in the Mac’s order', () => {
    const mac = { auto_start: true, columns: ['a'], advisor_planner_picks: true, same: [1, { a: 2 }] };
    const remote = { same: [1, { a: 2 }], advisor_planner_picks: false, columns: ['b'], auto_start: false };
    expect(settingsDiff(mac, remote).map((d) => d.key)).toEqual(['auto_start', 'columns', 'advisor_planner_picks']);
    expect(settingsDiff(mac, remote)[0]).toEqual({ key: 'auto_start', mac: true, remote: false });
  });

  it('leaves out keys only one side knows, and a machine’s own', () => {
    const own = Object.fromEntries(OWN_KEYS.map((k) => [k, 1]));
    const other = Object.fromEntries(OWN_KEYS.map((k) => [k, 2]));
    expect(OWN_KEYS).toEqual(['worktree_root', 'base_branch', 'max_concurrent']);
    expect(settingsDiff({ ...own, newer: 1 }, { ...other, older: 1 })).toEqual([]);
  });

  it('equal configs differ nowhere', () => {
    expect(settingsDiff({ a: [1], b: null }, { a: [1], b: null })).toEqual([]);
  });
});
