import { vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn(async (..._a: unknown[]) => undefined));
const channels = vi.hoisted(() => [] as { onmessage: (m: unknown) => void }[]);
vi.mock('@tauri-apps/api/core', () => ({
  invoke,
  Channel: class {
    onmessage: (m: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

import { AgmenApi } from './api.service';

describe('AgmenApi', () => {
  beforeEach(() => {
    invoke.mockClear();
    channels.length = 0;
  });

  it('createAgent invokes create_agent', async () => {
    await new AgmenApi().createAgent('w1', 'bob');
    expect(invoke).toHaveBeenCalledWith('create_agent', { workspaceId: 'w1', name: 'bob' });
  });

  it('attachPane passes a Channel and forwards ArrayBuffer as Uint8Array', async () => {
    const got: Uint8Array[] = [];
    await new AgmenApi().attachPane('a1', 80, 24, (b) => got.push(b));
    const [cmd, args] = invoke.mock.calls[0] as unknown as [string, any];
    expect(cmd).toBe('attach_pane');
    expect(args).toMatchObject({ agentId: 'a1', cols: 80, rows: 24 });
    expect(args.onData).toBe(channels[0]);
    channels[0].onmessage(new Uint8Array([1, 2, 3]).buffer);
    expect(got[0]).toBeInstanceOf(Uint8Array);
    expect(Array.from(got[0])).toEqual([1, 2, 3]);
  });
});
