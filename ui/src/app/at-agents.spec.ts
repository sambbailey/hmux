import { agentChip, agentsFor, chipAgent } from './at-agents';
import { AgentDto } from './api.service';

const a = (id: string, name: string, status = 'idle', more: Partial<AgentDto> = {}): AgentDto => ({ id, name, status, kind: 'acp', ...more });

describe('agentsFor', () => {
  const all = [
    a('me', 'Claude'), a('old', 'Old', 'done', { statusChangedMs: 1 }), a('new', 'New', 'done', { statusChangedMs: 9 }),
    a('run', 'Fix login', 'running'), a('ask', 'Release', 'needs_you'), a('sh', 'dev server', 'idle', { kind: 'shell', statusChangedMs: 5 }),
    a('sub', 'helper', 'running', { parentId: 'run' }), a('rev', 'Reviewer', 'running', { reviewOf: 'run' }), a('plan', 'Plan T-1', 'running', { planOf: 'T-1' }),
  ];
  const ids = (q: string, list = all) => agentsFor(list, 'me', q).map((x) => x.id);

  it('orders by need, work and time, with planning chats, without itself, subagents and reviewers', () => {
    expect(ids('')).toEqual(['ask', 'run', 'plan', 'new', 'sh']);
    expect(ids('', [...all, a('six', 'Six', 'needs_you')]).length).toBe(5);
  });
  it('finds every name with the text, and none for a path', () => {
    expect(ids('LOG')).toEqual(['run']);
    expect(ids('t-1')).toEqual(['plan']);
    expect(ids('zzz')).toEqual([]);
    expect(ids('src/')).toEqual([]);
    expect(ids('~')).toEqual([]);
    expect(ids('..')).toEqual([]);
  });
});

describe('agent chips', () => {
  it('carry the id and a name that is one plain file name', () => {
    expect(agentChip({ id: 'a1', name: 'Fix login' })).toBe('agent:a1/Fix login');
    expect(chipAgent('agent:a1/Fix login')).toEqual({ id: 'a1', name: 'Fix login' });
    expect(agentChip({ id: 'a1', name: 'ui/logo.png' })).toBe('agent:a1/ui-logo-png');
    expect(agentChip({ id: 'a1', name: '..' })).toBe('agent:a1/agent');
    expect(chipAgent('/p/a.ts')).toBeNull();
  });

  it('leaves Local tabs out: their chat stays on this Mac', () => {
    const local: AgentDto = { id: 'l', name: 'Local', status: 'idle', kind: 'acp', acpAgent: 'local' };
    expect(agentsFor([local], 'me', '')).toEqual([]);
    expect(agentsFor([local], 'me', 'loc')).toEqual([]);
  });
});
