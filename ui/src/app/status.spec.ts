import { agentStatusLabel, effectiveKind, limitWaitMs, statusLabel } from './status';

describe('statusLabel', () => {
  it('maps_known_statuses', () => {
    expect(statusLabel('running')).toBe('Running');
    expect(statusLabel('needs_you')).toBe('Needs you');
    expect(statusLabel('done')).toBe('Done');
    expect(statusLabel('idle')).toBe('Idle');
    expect(statusLabel('stopped')).toBe('Stopped');
  });
  it('passes_unknown_through', () => {
    expect(statusLabel('weird')).toBe('weird');
  });
});

describe('effectiveKind', () => {
  it('is_claude_for_claude_agents_and_terminals_running_claude', () => {
    const a = (kind: 'claude' | 'shell' | undefined, claudeActive?: boolean) => ({ id: 'x', name: 'x', status: 'idle', kind, claudeActive });
    expect(effectiveKind(a('claude'))).toBe('claude');
    expect(effectiveKind(a(undefined))).toBe('claude');
    expect(effectiveKind(a('shell'))).toBe('shell');
    expect(effectiveKind(a('shell', false))).toBe('shell');
    expect(effectiveKind(a('shell', true))).toBe('claude');
  });
});

describe('waiting for the usage limit', () => {
  it('counts only while the agent runs', () => {
    expect(limitWaitMs({ status: 'running', limitedUntil: 1_000 })).toBe(1_000_000);
    expect(limitWaitMs({ status: 'running' })).toBeNull();
    expect(limitWaitMs({ status: 'idle', limitedUntil: 1_000 })).toBeNull();
  });
  it('replaces the Running label', () => {
    expect(agentStatusLabel({ status: 'running', limitedUntil: 1_000 })).toBe('Waiting for limit');
    expect(agentStatusLabel({ status: 'running' })).toBe('Running');
    expect(agentStatusLabel({ status: 'stopped', limitedUntil: 1_000 })).toBe('Stopped');
  });
});
