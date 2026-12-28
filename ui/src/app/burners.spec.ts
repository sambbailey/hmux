import type { AgentDto, Heat, SubagentDto } from './api.service';
import { Burner, burnersOf, DOTS_MAX, fold } from './burners';
import type { SubName, SubState } from './subagent-names.service';

const lead = (o: Partial<AgentDto> = {}): AgentDto => ({ id: 'l', name: 'Lead', status: 'running', kind: 'claude', ...o });
const name = (id: string, state: SubState) => ({ id, name: `n-${id}`, state }) as SubName;
const sub = (id: string, startedMs: number, o: Partial<SubagentDto> = {}): SubagentDto => ({ id, agentType: 'Explore', label: `n-${id}`, startedMs, running: true, ...o });
const none = () => null;

describe('burnersOf', () => {
  it('a Claude tab: its working and asking subagents, in the order they started', () => {
    const heats: Record<string, Heat> = { a: 'slow', d: 'quiet' };
    const names = [name('a', 'working'), name('b', 'done'), name('c', 'needs_you'), name('d', 'working'), name('e', 'failed')];
    expect(burnersOf(lead({ kind: 'acp' }), names, (id) => heats[id] ?? null)).toEqual([
      { id: 'a', name: 'n-a', state: 'slow' },
      { id: 'c', name: 'n-c', state: 'needs_you' },
      { id: 'd', name: 'n-d', state: 'quiet' },
    ]);
  });

  it('a terminal tab: running and silent subagents by start time, finished ones left out', () => {
    const l = lead({ subagents: [sub('new', 30), sub('old', 10, { running: false, silent: true }), sub('done', 5, { running: false }), sub('untitled', 20, { label: null })] });
    const heat = (agentId: string, s?: string): Heat | null => (agentId === 'l' && s === 'old' ? 'quiet' : 'active');
    expect(burnersOf(l, [], heat)).toEqual([
      { id: 'old', name: 'n-old', state: 'quiet' },
      { id: 'untitled', name: 'Explore', state: 'active' },
      { id: 'new', name: 'n-new', state: 'active' },
    ]);
  });

  it('a subagent waiting for the usage limit is not active', () => {
    const names = [name('a', 'working'), name('b', 'working')];
    expect(burnersOf(lead({ kind: 'acp' }), names, none, (id) => id === 'b').map((b) => b.state)).toEqual(['active', 'limited']);
  });

  it('a terminal subagent asking for permission needs you, until the lead no longer does', () => {
    const subagents = [sub('a', 1), sub('b', 2, { needsYou: true })];
    const states = (status: string) => burnersOf(lead({ status, subagents }), [], () => 'quiet').map((b) => b.state);
    expect(states('needs_you')).toEqual(['quiet', 'needs_you']);
    expect(states('running')).toEqual(['quiet', 'quiet']);
  });

  it('burners without heat (an older runtime) are active', () => {
    expect(burnersOf(lead({ subagents: [sub('a', 1)] }), [], none)[0].state).toBe('active');
  });
});

describe('fold', () => {
  const many = (n: number, state: (i: number) => Burner['state'] = () => 'active'): Burner[] => Array.from({ length: n }, (_, i) => ({ id: `${i}`, name: '', state: state(i) }));

  it('shows up to three as they are', () => {
    expect(fold([])).toEqual({ shown: [], count: 0 });
    expect(fold(many(DOTS_MAX))).toEqual({ shown: many(3), count: 0 });
  });

  it('more become one, in the most urgent state, and how many', () => {
    const state = (states: Burner['state'][]) => {
      const f = fold(many(states.length, (i) => states[i]));
      return [f.shown.map((b) => b.state), f.count];
    };
    expect(state(['active', 'quiet', 'slow', 'needs_you', 'active'])).toEqual([['needs_you'], 5]);
    expect(state(['active', 'slow', 'quiet', 'active'])).toEqual([['quiet'], 4]);
    expect(state(['limited', 'slow', 'slow', 'active'])).toEqual([['active'], 4]);
    expect(state(['limited', 'limited', 'limited', 'limited'])).toEqual([['limited'], 4]);
  });
});
