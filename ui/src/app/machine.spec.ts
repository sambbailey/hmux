import type { MachineStatsDto } from './api.service';
import { CPU_HIGH, level, loadGroups, memLevel, memLine, memPct, memText } from './machine';

const GB = 1024 ** 3;
const stats = (over: Partial<MachineStatsDto> = {}): MachineStatsDto => ({
  cpuPct: 34, cores: 10, memUsedBytes: 22.7 * GB, memTotalBytes: 32 * GB, pressure: 'normal', tabs: [],
  hmux: { cpuPct: 3, memBytes: 0.4 * GB }, other: { cpuPct: 2, memBytes: 18.5 * GB }, ...over,
});
const loadRows = (s: MachineStatsDto) => loadGroups(s).flatMap((g) => g.rows);
const tab = (n: number) => ({ agentId: `a${n}`, name: `tab ${n}`, cpuPct: 1.4, memBytes: GB });

describe('machine', () => {
  it('writes memory in MB below a gigabyte', () => {
    expect([640 * 1024 ** 2, 1023.6 * 1024 ** 2, 1.9 * GB].map(memText)).toEqual(['640 MB', '1.0 GB', '1.9 GB']);
  });

  it('says how much memory is used and what macOS makes of it', () => {
    expect(memPct(stats())).toBe(71);
    expect(memLine(stats())).toBe('22.7 of 32 GB · pressure normal');
    expect(memLine(stats({ pressure: 'warn' }))).toBe('22.7 of 32 GB · running low');
  });

  it('turns amber, then red, by percent', () => {
    expect([79, 80, 94, 95].map((p) => level(p, CPU_HIGH))).toEqual(['ok', 'warn', 'warn', 'crit']);
    const mem = (pct: number, pressure: MachineStatsDto['pressure'] = 'normal') => memLevel(stats({ memUsedBytes: pct * GB, memTotalBytes: 100 * GB, pressure }));
    expect([mem(79), mem(80), mem(91), mem(92)]).toEqual(['ok', 'warn', 'warn', 'crit']);
    // macOS can say so sooner.
    expect([mem(60, 'warn'), mem(60, 'critical'), mem(95, 'warn')]).toEqual(['warn', 'crit', 'crit']);
  });

  it('lists tabs, then hmux and everything else', () => {
    const rows = loadRows(stats({ tabs: [tab(1)] }));
    expect(rows.map((r) => [r.name, r.cpu, r.mem, r.muted])).toEqual([
      ['tab 1', '1%', '1.0 GB', false],
      ['hmux', '3%', '410 MB', true],
      ['Everything else', '2%', '18.5 GB', true],
    ]);
  });

  it('folds many tabs into one line, never a single one', () => {
    const names = (n: number) => loadRows(stats({ tabs: Array.from({ length: n }, (_, i) => tab(i + 1)) })).map((r) => r.name);
    expect(names(6)).toHaveLength(8);
    expect(names(8).slice(4, 6)).toEqual(['tab 5', '3 more tabs']);
  });

  it('puts a simulator under the tab that runs it', () => {
    const phone = { udid: 'u1', name: 'iPhone 17', cpuPct: 31, memBytes: 3 * GB };
    const groups = loadGroups(stats({ tabs: [{ ...tab(1), sims: [phone] }, tab(2)], simRendering: { cpuPct: 9, memBytes: GB }, top: [{ name: 'usernoted', cpuPct: 2, memBytes: GB }] }));
    expect(groups.map((g) => g.title)).toEqual(['By tab, with its simulators']);
    expect(groups[0].rows.map((r) => (r.nested ? '- ' : '') + r.name)).toEqual(['tab 1', '- iPhone 17', 'tab 2', 'Simulator rendering', 'hmux', 'Everything else', '- usernoted']);
  });

  it('keeps simulators of no tab apart', () => {
    const ipad = { udid: 'u2', name: 'iPad Air', cpuPct: 22, memBytes: 2 * GB };
    const groups = loadGroups(stats({ tabs: [tab(1)], sims: [ipad] }));
    expect(groups.map((g) => [g.title, g.rows[0].name, g.rows[0].kind])).toEqual([['By tab', 'tab 1', undefined], ['Not from a tab', 'iPad Air', 'simulator']]);
  });
});
