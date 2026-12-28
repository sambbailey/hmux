import { describe, expect, it, vi } from 'vitest';
import { Alerts, AlertsInfo, shown } from './alerts';

const info: AlertsInfo = { phoneId: 'p', name: 'iPhone', token: '0a', sandbox: true };

function setup(over: Partial<{ info: AlertsInfo | null; visible: boolean }> = {}) {
  const d = {
    visible: over.visible ?? true,
    info: vi.fn(async () => (over.info === undefined ? info : over.info)),
    register: vi.fn(async (_id: string, _i: AlertsInfo): Promise<unknown> => ({ registered: true })),
    seen: vi.fn(async (_n: number) => {}),
  };
  const a = new Alerts({ visible: () => d.visible, info: d.info, register: d.register, seen: d.seen });
  return { a, d };
}

describe('shown', () => {
  const up = (lastSeen: number | null) => ({ up: true, lastSeen });

  it('is the count once every machine has answered since the app came to the front', () => {
    expect(shown([up(105), up(101)], 2, 100)).toBe(2);
    expect(shown([up(100)], 0, 100)).toBe(0);
  });

  it('is unknown while one is down, silent, or only answered before', () => {
    expect(shown([up(105), { up: false, lastSeen: 104 }], 2, 100)).toBeNull();
    expect(shown([up(null)], 0, 100)).toBeNull();
    expect(shown([up(99)], 0, 100)).toBeNull();
    expect(shown([], 0, 100)).toBeNull();
  });
});

describe('Alerts', () => {
  it('asks for alerts only once a machine is connected', async () => {
    const { a, d } = setup();
    await a.connected([]);
    expect(d.info).not.toHaveBeenCalled();
    await a.connected(['mac']);
    expect(d.info).toHaveBeenCalledTimes(1);
  });

  it('registers with each machine, at each connect', async () => {
    const { a, d } = setup();
    await a.connected(['mac']);
    await a.connected(['mac', 'box']);
    expect(d.register.mock.calls.map((c) => c[0])).toEqual(['mac', 'mac', 'box']);
    expect(d.register).toHaveBeenLastCalledWith('box', info);
  });

  it('does not say the owner has seen anything while the app is away', async () => {
    const { a, d } = setup({ visible: false });
    await a.connected(['mac']);
    a.list(3);
    expect(d.info).not.toHaveBeenCalled();
    expect(d.seen).not.toHaveBeenCalled();
  });

  it('does nothing when alerts are not allowed', async () => {
    const { a, d } = setup({ info: null });
    await a.connected(['mac']);
    expect(d.register).not.toHaveBeenCalled();
  });

  it('an older machine, or no address from Apple, is no error', async () => {
    const { a, d } = setup();
    d.register.mockImplementation(async (id) => (id === 'old' ? Promise.reject('no such method') : null));
    await expect(a.connected(['old', 'mac'])).resolves.toBeUndefined();
    expect(d.register).toHaveBeenCalledTimes(2);
    d.info.mockRejectedValueOnce('no address');
    await expect(a.connected(['mac'])).resolves.toBeUndefined();
  });

  it('the badge follows the list, once it is known', () => {
    const { a, d } = setup();
    a.list(null);
    a.list(2);
    a.list(0);
    expect(d.seen.mock.calls).toEqual([[2], [0]]);
  });
});
