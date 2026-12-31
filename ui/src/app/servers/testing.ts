import { signal } from '@angular/core';
import { vi } from 'vitest';
import type { ServerDto, ServerState } from '../api.service';
import { ServersService } from './servers.service';

/** For specs: a saved server, web-1 on deploy@web-1.example.com. */
export const server = (over: Partial<ServerDto> = {}): ServerDto => ({
  id: 'web-1', name: 'web-1', user: 'deploy', host: 'web-1.example.com', stayConnected: 'always', state: { kind: 'connected' }, openTabs: 0, ...over,
});

/** Every state, in the order of the design. */
export const STATES: ServerState[] = [
  { kind: 'connected' }, { kind: 'connecting' }, { kind: 'signIn' }, { kind: 'hostKeyChanged', message: 'Host key verification failed.' },
  { kind: 'offline', message: 'ssh: connect to host web port 22: Operation timed out' }, { kind: 'idle' },
];

/** For specs: a ServersService with these servers, and nothing behind it. */
export function fakeServers(list: ServerDto[] = [server()], available: string[] = []) {
  const servers = signal(list);
  const svc = {
    servers,
    available: signal(available),
    init: vi.fn(),
    refresh: vi.fn(async () => {}),
    byId: (id: string) => servers().find((s) => s.id === id),
    open: vi.fn(async () => ({ id: 'n1', name: 'web-1', status: 'idle', kind: 'shell' })),
    tryAgain: vi.fn(async () => {}),
    add: vi.fn(async () => 'new'),
    edit: vi.fn(async () => {}),
    remove: vi.fn(async () => {}),
  };
  return { svc, provider: { provide: ServersService, useValue: svc } };
}
