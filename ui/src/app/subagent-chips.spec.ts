import { AgentDto, SubagentDto } from './api.service';
import { chipState, subagentTitle } from './subagent-chips';

const sa = (id: string, running = true, over: Partial<SubagentDto> = {}): SubagentDto => ({
  id,
  agentType: 'general-purpose',
  label: `agent ${id}`,
  startedMs: 1000,
  running,
  ...over,
});
const lead = (subagents: SubagentDto[] | undefined): AgentDto => ({ id: 'a1', name: 'lead', status: 'idle', subagents });

describe('chipState', () => {
  it('is empty without subagents', () => {
    expect(chipState(lead(undefined))).toEqual({ chips: [], overflow: [], running: 0 });
    expect(chipState(lead([]))).toEqual({ chips: [], overflow: [], running: 0 });
  });

  it('shows up to 5 chips in the given order, the rest as overflow, and counts running', () => {
    const all = ['1', '2', '3', '4', '5', '6', '7'].map((id, i) => sa(id, i < 4));
    const s = chipState(lead(all));
    expect(s.chips.map((c) => c.id)).toEqual(['1', '2', '3', '4', '5']);
    expect(s.overflow.map((c) => c.id)).toEqual(['6', '7']);
    expect(s.running).toBe(4);
  });
});

describe('subagentTitle', () => {
  it('names the type, the state, the current tool and the last message', () => {
    expect(subagentTitle(sa('1', true, { lastTool: 'Bash' }))).toBe('agent 1 · general-purpose · running · Bash');
    expect(subagentTitle(sa('1', false, { lastMessage: 'All done' }))).toBe('agent 1 · general-purpose · finished · All done');
    expect(subagentTitle(sa('1', false, { silent: true, lastTool: 'Bash' }))).toBe('agent 1 · general-purpose · quiet · Bash');
    expect(chipState(lead([sa('1', false, { silent: true }), sa('2', false)])).running).toBe(1);
    expect(subagentTitle(sa('1', true, { label: null }))).toBe('general-purpose · running');
  });
});
