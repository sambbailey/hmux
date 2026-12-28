import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { Subject } from 'rxjs';
import { vi } from 'vitest';
import { RemoteDto, RemotesService, RemoteStatus } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { ServerCalls } from './server-calls.service';

const remote = (id: string): RemoteDto => ({ id, name: id, sshHost: id, daemonPort: 7777 });

describe('ServerCalls', () => {
  let answers: Record<string, () => Promise<unknown>>;
  let call: ReturnType<typeof vi.fn>;
  const status = signal<Record<string, RemoteStatus>>({});

  beforeEach(() => {
    vi.useFakeTimers();
    status.set({ box: { state: 'connected' }, old: { state: 'connected' } });
    answers = {
      [LOCAL]: async () => [{ agentId: 'a', action: 'Edit a.ts' }],
      box: async () => [{ agentId: 'b', action: 'Bash cargo test' }],
      old: () => Promise.reject('no such method: last_actions'),
    };
    call = vi.fn((_: string, a: { connectionId: string }) => answers[a.connectionId]());
    TestBed.configureTestingModule({
      providers: [
        { provide: RoutingTransport, useValue: { call, resync$: new Subject<void>() } },
        { provide: RemotesService, useValue: { remotes: signal([remote('box'), remote('old')]), status } },
      ],
    });
  });
  afterEach(() => vi.useRealTimers());

  it('asks for the last 200 lines of a terminal, from its own machine', async () => {
    call.mockResolvedValue('$ ls');
    expect(await TestBed.inject(ServerCalls).terminalText('t1')).toBe('$ ls');
    expect(call).toHaveBeenCalledWith('terminal_text', { agentId: 't1', tail: 200 });
  });

  it('merges machines and ignores an old one', async () => {
    const error = vi.spyOn(console, 'error');
    const svc = TestBed.inject(ServerCalls);
    const stop = svc.watchActions();
    await vi.advanceTimersByTimeAsync(0);
    expect([...svc.lastActions()]).toEqual([['a', 'Edit a.ts'], ['b', 'Bash cargo test']]);
    expect(error).not.toHaveBeenCalled();
    stop();
  });

  it('asks again every 3 s, and stops', async () => {
    const svc = TestBed.inject(ServerCalls);
    const stop = svc.watchActions();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(call).toHaveBeenCalledTimes(6);
    stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(call).toHaveBeenCalledTimes(6);
  });

  it('forgets a machine that went away', async () => {
    const svc = TestBed.inject(ServerCalls);
    const stop = svc.watchActions();
    await vi.advanceTimersByTimeAsync(0);
    status.set({ box: { state: 'reconnecting' } as RemoteStatus });
    await vi.advanceTimersByTimeAsync(3_000);
    expect([...svc.lastActions().keys()]).toEqual(['a']);
    stop();
  });
});
