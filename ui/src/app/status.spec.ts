import { effectiveKind, statusLabel } from './status';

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
