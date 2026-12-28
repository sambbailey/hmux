import type { MachineStatsDto } from './api.service';
import { loadRows, memLine, memPct, memText } from './machine';

const GB = 1024 ** 3;
const stats = (over: Partial<MachineStatsDto> = {}): MachineStatsDto => ({
  cpuPct: 34, cores: 10, memUsedBytes: 22.7 * GB, memTotalBytes: 32 * GB, pressure: 'normal', tabs: [],
  hmux: { cpuPct: 3, memBytes: 0.4 * GB }, other: { cpuPct: 2, memBytes: 18.5 * GB }, ...over,
});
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
});
