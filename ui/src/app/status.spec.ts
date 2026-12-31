import { agentStatusLabel, checksLabel, checksOf, checksTab, effectiveKind, limitWaitMs, shownStatus, statusLabel } from './status';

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

describe('a ticket at its checks', () => {
  const waiting = { state: 'waiting' as const, holder: 'T-54', sinceMs: 1_000 };
  const unknown = { state: 'waiting' as const, sinceMs: 1_000 };
  const running = { state: 'running' as const, sinceMs: 1_000 };

  it('is worded as waiting, after the holder when known, or running', () => {
    expect(checksLabel(waiting)).toBe('Waiting to run checks · after T-54');
    expect(checksLabel(unknown)).toBe('Waiting to run checks');
    expect(checksLabel(running)).toBe('Running checks');
    expect(checksTab(waiting, 131_000)).toBe('queued 2:10');
    expect(checksTab(running, 186_000)).toBe('checks 3:05');
  });

  it('says when it waits for disk space', () => {
    const disk = { state: 'disk' as const, sinceMs: 1_000 };
    expect(checksLabel(disk)).toBe('Checks waiting for disk space');
    expect(checksTab(disk, 131_000)).toBe('disk 2:10');
    expect(agentStatusLabel({ status: 'done', checks: disk })).toBe('Checks waiting for disk space');
  });

  it('counts as running, whether the turn goes on or has ended', () => {
    for (const status of ['running', 'done', 'idle']) {
      expect(checksOf({ status, checks: running })).toBe(running);
      expect(shownStatus({ status, checks: running })).toBe('running');
      expect(agentStatusLabel({ status, checks: waiting })).toBe('Waiting to run checks · after T-54');
    }
  });

  it('gives way to Needs you and Stopped, and is nothing without checks', () => {
    for (const status of ['needs_you', 'stopped']) {
      expect(checksOf({ status, checks: running })).toBeNull();
      expect(shownStatus({ status, checks: running })).toBe(status);
      expect(agentStatusLabel({ status, checks: running })).toBe(statusLabel(status));
    }
    expect(checksOf({ status: 'done' })).toBeNull();
    expect(shownStatus({ status: 'done' })).toBe('done');
  });
});
