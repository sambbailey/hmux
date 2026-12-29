import { AgentDto, WorkspaceDto } from '../api.service';
import { columnsFor, deal, matches, wallBoxes, WallContext, wallCounts } from './wall';

const NOW = 10_000_000;
const MIN = 60_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', statusChangedMs: NOW - 5 * MIN, ...over });
const ws = (id: string, agents: AgentDto[], over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents, groups: [], ...over });
const ctx = (over: Partial<WallContext> = {}): WallContext => ({
  now: NOW,
  lastActions: new Map(),
  elapsed: () => '3:05',
  quiet: () => null,
  reason: () => null,
  tabOpen: () => false,
  ...over,
});
const row = (a: AgentDto, over: Partial<WallContext> = {}) => wallBoxes([ws('w', [a])], ctx(over))[0].rows[0];

describe('wall', () => {
  it('keeps the saved order', () => {
    const list = [ws('home', [], { isHome: true }), ws('b', []), ws('a', [])];
    expect(wallBoxes(list, ctx()).map((b) => b.ws.id)).toEqual(['home', 'b', 'a']);
  });

  it('a box never moves', () => {
    const place = (status: string, quiet: string | null) => {
      const list = ['w1', 'w2', 'w3', 'w4', 'w5'].map((id, i) => ws(id, i === 3 ? [agent('x', { status })] : []));
      return deal(wallBoxes(list, ctx({ quiet: () => quiet })), 3).map((c) => c.map((b) => b.ws.id));
    };
    for (const s of ['running', 'needs_you', 'done', 'idle', 'stopped', 'error'])
      for (const q of [null, '9m']) expect(place(s, q)).toEqual([['w1', 'w4'], ['w2', 'w5'], ['w3']]);
  });

  it('has fewer columns in a narrower window', () => {
    expect([1360, 1200, 1199, 700, 640, 639].map(columnsFor)).toEqual([3, 3, 2, 2, 2, 1]);
  });

  it('rows follow the sidebar: agents, a lead’s team after it, then terminals', () => {
    const list = [ws('w', [
      agent('shell', { kind: 'shell' }),
      agent('lead'),
      agent('plain', { parentId: 'lead' }),
      agent('mate', { parentId: 'lead' }),
      agent('review', { reviewOf: 'lead' }),
      agent('other'),
    ])];
    const rows = wallBoxes(list, ctx({ tabOpen: (a) => a.id === 'mate' }))[0].rows;
    expect(rows.map((r) => [r.agent.id, r.under])).toEqual([['lead', null], ['mate', 'lead'], ['review', 'lead'], ['other', null], ['shell', null]]);
  });

  it('a planning chat has a row only while it needs you', () => {
    const list = (status: string) => [ws('w', [agent('p', { planOf: 'T-3', status })])];
    expect(wallBoxes(list('running'), ctx())[0].rows).toEqual([]);
    expect(wallBoxes(list('needs_you'), ctx())[0].rows.map((r) => r.agent.id)).toEqual(['p']);
  });

  it('says what each did last, and for how long', () => {
    const did = { lastActions: new Map([['a', 'Edit a.rs']]) };
    expect(row(agent('a', { status: 'running' }), did)).toMatchObject({ state: 'working', line: 'Edit a.rs', time: '3:05' });
    expect(row(agent('b', { status: 'running' }))).toMatchObject({ line: 'Running' });
    expect(row(agent('a', { status: 'running' }), { ...did, quiet: () => '9m' })).toMatchObject({ state: 'quiet', line: 'Edit a.rs', time: 'quiet 9m' });
    expect(row(agent('a', { status: 'needs_you' }), { ...did, reason: () => 'Needs permission: Bash' })).toMatchObject({ state: 'needs_you', line: 'Needs permission: Bash', time: '5m' });
    expect(row(agent('a', { status: 'done' }), did)).toMatchObject({ state: 'done', line: 'Edit a.rs', time: '5m ago' });
    expect(row(agent('a', { status: 'idle' }))).toMatchObject({ state: 'idle', time: '5m' });
    expect(row(agent('a', { status: 'running', limitedUntil: 99 }), did)).toMatchObject({ state: 'working', line: 'Waiting for limit' });
    expect(row(agent('t', { kind: 'shell' }))).toMatchObject({ state: 'idle', line: 'Terminal' });
    expect(row(agent('c', { kind: 'shell', runName: 'dev' }))).toMatchObject({ state: 'working', line: 'Running', time: '5:00' });
    expect(row(agent('n', { statusChangedMs: undefined }))).toMatchObject({ time: '' });
  });

  it('counts', () => {
    const list = [ws('w', [agent('n', { status: 'needs_you' }), agent('q', { status: 'running' }), agent('r1', { status: 'running' })]), ws('v', [agent('r2', { status: 'running' }), agent('d', { status: 'done' }), agent('i')])];
    const boxes = wallBoxes(list, ctx({ quiet: (a) => (a.id === 'q' ? '4m' : null) }));
    expect(wallCounts(boxes)).toEqual({ all: 6, needs_you: 1, quiet: 1, working: 2, done: 1 });
  });

  it('text matches agent and workspace names, ignoring case', () => {
    const [box] = wallBoxes([ws('w', [agent('a', { name: 'Fix Cart' }), agent('b', { name: 'Docs' })], { name: 'Storefront' })], ctx());
    const hits = (text: string, filter: 'all' | 'done' = 'all') => box.rows.filter((r) => matches(r, box, filter, text)).map((r) => r.agent.name);
    expect(hits(' cart ')).toEqual(['Fix Cart']);
    expect(hits('STORE')).toEqual(['Fix Cart', 'Docs']);
    expect(hits('nope')).toEqual([]);
    expect(hits('store', 'done')).toEqual([]);
  });
});
