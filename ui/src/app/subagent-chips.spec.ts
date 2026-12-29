import { SubagentDto } from './api.service';
import { atWork } from './subagent-chips';

const sa = (running: boolean, silent?: boolean): SubagentDto => ({ id: '1', agentType: 'general-purpose', label: 'agent 1', startedMs: 1000, running, silent });

describe('atWork', () => {
  it('counts a running or only silent subagent, not a finished one', () => {
    expect([sa(true), sa(false, true), sa(false)].map(atWork)).toEqual([true, true, false]);
  });
});
