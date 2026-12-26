import { MockHmuxApi } from './mock-api';
import { setClaudeModels } from './model';

describe('demo data', () => {
  it('starts before the model list has loaded, and the limit scenario has a waiting tab', async () => {
    setClaudeModels([]);
    const s = await new MockHmuxApi('limit', true).getState();
    const a = s.workspaces.flatMap((w) => w.agents).find((x) => x.id === 'a13')!;
    expect(a.status).toBe('running');
    expect(a.limitedUntil).toBeGreaterThan(Date.now() / 1000);
  });
});
