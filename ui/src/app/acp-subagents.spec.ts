import { AcpSubagentDto, AgentDto } from './api.service';
import { lookOf } from './mate/looks';
import { chipsFor, isTeammateTab, landing, reviewMark, orderTabs, reviewsOf, subsOf, topLevel } from './acp-subagents';

const ag = (id: string, parentId?: string): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', ...(parentId ? { parentId } : {}) });
const dto = (id: string, over: Partial<AcpSubagentDto> = {}): AcpSubagentDto => ({
  id,
  name: id,
  state: { type: 'ready' },
  running: false,
  needsYou: false,
  ownerTouched: false,
  teammate: false,
  ended: false,
  tidied: false,
  worktreeBranch: null,
  agent: ag(id, 'lead'),
  ...over,
});

describe('acp subagent tabs', () => {
  const agents = [ag('a'), ag('b'), ag('s1', 'a'), ag('c'), ag('s2', 'a')];

  it('a ticket planning chat is never a tab of its own', () => {
    const withPlanner = [ag('a'), { ...ag('p'), planOf: 'T-9' }, ag('b')];
    expect(topLevel(withPlanner).map((a) => a.id)).toEqual(['a', 'b']);
    expect(orderTabs(withPlanner).map((a) => a.id)).toEqual(['a', 'b']);
  });

  it('orderTabs puts subagents after their lead', () => {
    expect(orderTabs(agents).map((a) => a.id)).toEqual(['a', 's1', 's2', 'b', 'c']);
  });

  it('topLevel leaves out subagents, subsOf finds a lead’s in list order', () => {
    expect(topLevel(agents).map((a) => a.id)).toEqual(['a', 'b', 'c']);
    expect(subsOf(agents, 'a').map((a) => a.id)).toEqual(['s1', 's2']);
    expect(subsOf(agents, 'b')).toEqual([]);
  });

  it('a subagent whose lead is gone still shows (as its own tab)', () => {
    expect(topLevel([ag('x', 'gone')]).map((a) => a.id)).toEqual(['x']);
  });

  it('chipsFor lists the closed subagents and marks the ones that need you', () => {
    const subs = [dto('s1', { running: true }), dto('s2', { needsYou: true }), dto('s3')];
    const chips = chipsFor(subs, new Set(['s3']));
    expect(chips).toEqual([
      { id: 's1', name: 's1', job: 'plain', look: lookOf({ name: 's1' }), running: true, needsYou: false },
      { id: 's2', name: 's2', job: 'plain', look: lookOf({ name: 's2' }), running: false, needsYou: true },
    ]);
  });

  it('chipsFor leaves out subagents hmux tidied away', () => {
    const chips = chipsFor([dto('done', { tidied: true }), dto('kept')], new Set());
    expect(chips.map((c) => c.id)).toEqual(['kept']);
  });

  it('plain Claude tab: no subagents, no chips', () => {
    expect(chipsFor([], new Set())).toEqual([]);
  });
});

describe('ticket reviewer tabs', () => {
  const rv = (id: string, reviewOf: string): AgentDto => ({ ...ag(id), reviewOf });
  it('group after their lead, and are top level only when the lead is gone', () => {
    const agents = [ag('a'), rv('r', 'a'), ag('s', 'a'), ag('b')];
    expect(topLevel(agents).map((a) => a.id)).toEqual(['a', 'b']);
    expect(reviewsOf(agents, 'a').map((a) => a.id)).toEqual(['r']);
    expect(subsOf(agents, 'a').map((a) => a.id)).toEqual(['s']);
    expect(orderTabs(agents).map((a) => a.id)).toEqual(['a', 's', 'r', 'b']);
    expect(topLevel([rv('r', 'gone'), ag('b')]).map((a) => a.id)).toEqual(['r', 'b']);
  });
});

describe('teammate helpers', () => {

  it('isTeammateTab: a teammate that has not ended', () => {
    expect(isTeammateTab(dto('m', { teammate: true }))).toBe(true);
    expect(isTeammateTab(dto('m', { teammate: true, ended: true }))).toBe(false);
    expect(isTeammateTab(dto('m'))).toBe(false);
  });

  it('landing: a plain subagent, or one not listed yet, goes to its lead; everything else stays', () => {
    const list = [ag('a'), ag('b'), ag('s1', 'a'), ag('s2', 'a'), ag('lost', 'gone'), { ...ag('r1'), reviewOf: 'a' }];
    const subs = [dto('s1'), dto('s2', { teammate: true })];
    expect(landing('s1', list, subs)).toBe('a');
    expect(landing('s2', list, subs)).toBe('s2');
    expect(landing('s1', list, [])).toBe('a');
    expect(landing('lost', list, subs)).toBe('lost');
    expect(landing('r1', list, subs)).toBe('r1');
    expect(landing('b', list, subs)).toBe('b');
  });

  it('reviewMark: the most urgent of a lead’s reviewers; an idle or stopped one says nothing', () => {
    const rev = (id: string, status: AgentDto['status'], of = 'a') => ({ ...ag(id), status, reviewOf: of });
    const mark = (...l: AgentDto[]) => reviewMark([ag('a'), ...l], 'a');
    expect(mark()).toBeNull();
    expect(mark(rev('r', 'running', 'b'))).toBeNull();
    expect([mark(rev('r', 'idle')), mark(rev('r', 'stopped'))]).toEqual([null, null]);
    expect(mark(rev('r', 'done'))).toBe('done');
    expect(mark(rev('r', 'done'), rev('q', 'running'))).toBe('working');
    expect(mark(rev('q', 'running'), rev('r', 'needs_you'))).toBe('needs_you');
  });
});
