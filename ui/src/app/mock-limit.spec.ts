import { MockHmuxApi } from './mock-api';
import { setClaudeModels } from './model';

describe('demo data', () => {
  it('the checks scenario has one ticket waiting and one running, on its tab and on the board', async () => {
    const api = new MockHmuxApi('checks', true);
    const agents = (await api.getState()).workspaces.flatMap((w) => w.agents);
    const tickets = (await api.boardState('w1')).tickets;
    for (const [id, status, state] of [['k55', 'done', 'waiting'], ['k54', 'idle', 'running']]) {
      const a = agents.find((x) => x.id === id)!;
      expect([a.status, a.checks?.state]).toEqual([status, state]);
      expect(tickets.find((t) => t.agentId === id)!.checks).toEqual(a.checks && { ...a.checks, sinceMs: expect.any(Number) });
    }
  });

  it('starts before the model list has loaded, and the limit scenario has a waiting tab', async () => {
    setClaudeModels([]);
    const s = await new MockHmuxApi('limit', true).getState();
    const a = s.workspaces.flatMap((w) => w.agents).find((x) => x.id === 'a13')!;
    expect(a.status).toBe('running');
    expect(a.limitedUntil).toBeGreaterThan(Date.now() / 1000);
  });
});
