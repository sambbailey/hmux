import { TestBed } from '@angular/core/testing';
import { AgentDto, HeatDto } from './api.service';
import { HeatService } from './heat.service';

const T = 1_800_000_000_000;
const MIN = 60_000;
const quiet = (agentId: string, silentMs = 9 * MIN, sub: string | null = null): HeatDto => ({ agentId, sub, heat: 'quiet', silentMs });

describe('HeatService', () => {
  let s: HeatService;
  beforeEach(() => (s = TestBed.inject(HeatService)));

  it('counts the silence on from the moment the event arrived', () => {
    s.apply(quiet('a'), T);
    expect(s.heat('a')).toBe('quiet');
    expect(s.quietFor('a', undefined, T)).toBe('9m');
    expect(s.quietFor('a', undefined, T + MIN)).toBe('10m');
    expect(s.quietFor('a', undefined, T + 56 * MIN)).toBe('1h 5m');
  });

  it('has a quiet time only for a quiet one', () => {
    s.apply({ agentId: 'a', sub: null, heat: 'slow', silentMs: 20_000 }, T);
    expect(s.heat('a')).toBe('slow');
    expect(s.quietFor('a', undefined, T)).toBeNull();
    expect(s.heat('b')).toBeNull();
  });

  it('keeps a subagent apart from its lead, and drops one that ended', () => {
    s.apply(quiet('a', 9 * MIN, 'x'), T);
    expect(s.heat('a')).toBeNull();
    expect(s.heat('a', 'x')).toBe('quiet');
    s.apply({ agentId: 'a', sub: 'x', heat: null, silentMs: 0 }, T);
    expect(s.heat('a', 'x')).toBeNull();
  });

  it('a fetched state replaces what it knew, except events newer than the fetch', () => {
    s.apply(quiet('old'), T);
    s.apply(quiet('new'), T + 20);
    s.apply({ agentId: 'ended', sub: null, heat: null, silentMs: 0 }, T + 20);
    const active = (agentId: string): HeatDto => ({ agentId, sub: null, heat: 'active', silentMs: 0 });
    s.seed([active('new'), active('ended'), active('other')], T + 10, T + 30);
    expect([s.heat('old'), s.heat('new'), s.heat('ended'), s.heat('other')]).toEqual([null, 'quiet', null, 'active']);
    s.seed(undefined, T + 40, T + 50);
    expect(s.heat('new')).toBeNull();
  });

  it('a tab has heat only while it runs, and never while it waits for the usage limit', () => {
    s.apply(quiet('a'), T);
    const tab = (o: Partial<AgentDto> = {}): AgentDto => ({ id: 'a', name: 'n', status: 'running', kind: 'claude', ...o });
    expect(s.tabHeat(tab())).toBe('quiet');
    expect(s.tabQuiet(tab(), T)).toBe('9m');
    for (const o of [{ status: 'needs_you' }, { status: 'idle' }, { limitedUntil: 5 }, { kind: 'shell' as const }, { parentId: 'l' }, { reviewOf: 'l' }, { checks: { state: 'running' as const, sinceMs: 0 } }]) {
      expect(s.tabHeat(tab(o)), JSON.stringify(o)).toBeNull();
      expect(s.tabQuiet(tab(o), T)).toBeNull();
    }
  });
});
