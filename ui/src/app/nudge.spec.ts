import { needsYouNudge } from './nudge';
import { WorkspaceDto } from './api.service';

const ws = (id: string, agents: [string, string][]): WorkspaceDto => ({
  id,
  name: id.toUpperCase(),
  path: `/p/${id}`,
  agents: agents.map(([aid, status]) => ({ id: aid, name: aid, status })),
});

describe('needsYouNudge', () => {
  const list = [
    ws('w1', [['a1', 'running'], ['a2', 'needs_you']]),
    ws('w2', [['b1', 'needs_you'], ['b2', 'needs_you']]),
  ];

  it('is null when nothing else needs you', () => {
    expect(needsYouNudge([ws('w1', [['a1', 'needs_you']])], 'w1', 'a1')).toBeNull();
    expect(needsYouNudge([ws('w1', [['a1', 'running']])], 'w1', 'a1')).toBeNull();
  });

  it('prefers the current project, then counts the rest', () => {
    const n = needsYouNudge(list, 'w1', 'a1')!;
    expect(n.agent.id).toBe('a2');
    expect(n.otherProject).toBe(false);
    expect(n.more).toBe(2);
  });

  it('points at another project when the current one is clear', () => {
    const n = needsYouNudge(list, 'w1', 'a2')!;
    expect(n.agent.id).toBe('b1');
    expect(n.workspace.id).toBe('w2');
    expect(n.otherProject).toBe(true);
    expect(n.more).toBe(1);
  });

  it('skips terminals unless they are running claude', () => {
    const w: WorkspaceDto = {
      id: 'w1', name: 'W1', path: '/p',
      agents: [
        { id: 's1', name: 's1', status: 'needs_you', kind: 'shell' },
        { id: 's2', name: 's2', status: 'needs_you', kind: 'shell', claudeActive: true },
      ],
    };
    const n = needsYouNudge([w], 'w1', null)!;
    expect(n.agent.id).toBe('s2');
    expect(n.more).toBe(0);
  });
});
