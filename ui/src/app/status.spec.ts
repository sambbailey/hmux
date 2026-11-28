import { statusLabel } from './status';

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
