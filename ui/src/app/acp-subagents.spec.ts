import { AcpSubagentDto, AgentDto } from './api.service';
import { chipsFor, orderTabs, subsOf, topLevel } from './acp-subagents';

const ag = (id: string, parentId?: string): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', ...(parentId ? { parentId } : {}) });
const dto = (id: string, over: Partial<AcpSubagentDto> = {}): AcpSubagentDto => ({
  id,
  name: id,
  state: { type: 'ready' },
  running: false,
  needsYou: false,
  ownerTouched: false,
  agent: ag(id, 'lead'),
  ...over,
});

describe('acp subagent tabs', () => {
  const agents = [ag('a'), ag('b'), ag('s1', 'a'), ag('c'), ag('s2', 'a')];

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
      { id: 's1', name: 's1', running: true, needsYou: false },
      { id: 's2', name: 's2', running: false, needsYou: true },
    ]);
  });

  it('plain Claude tab: no subagents, no chips', () => {
    expect(chipsFor([], new Set())).toEqual([]);
  });
});
