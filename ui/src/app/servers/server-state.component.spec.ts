import { serverAddress, serverState, shortReason } from './server-state.component';
import { STATES } from './testing';

describe('a server’s state', () => {
  it('has a dot and words for each', () => {
    expect(STATES.map((s) => serverState(s))).toEqual([
      { tone: 'ok', label: 'Connected' },
      { tone: 'busy', label: 'Connecting…' },
      { tone: 'warn', label: 'Password needed' },
      { tone: 'err', label: 'Host key changed' },
      { tone: 'err', label: 'Offline' },
      { tone: 'idle', label: 'Not connected' },
    ]);
  });

  it('shortens what ssh said to its reason', () => {
    expect(shortReason('ssh: connect to host 192.0.2.14 port 22: Operation timed out\n')).toBe('Operation timed out');
    expect(shortReason('timed out')).toBe('Timed out');
    expect(shortReason('')).toBe('');
  });

  it('shows the address as it is typed', () => {
    expect(serverAddress({ user: 'deploy', host: 'web' })).toBe('deploy@web');
    expect(serverAddress({ host: 'web' })).toBe('web');
  });
});
