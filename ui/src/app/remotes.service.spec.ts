import { vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn(async (..._a: unknown[]): Promise<unknown> => undefined));
vi.mock('@tauri-apps/api/core', () => ({ invoke, Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

import { TestBed } from '@angular/core/testing';
import { BehaviorSubject, Subject } from 'rxjs';
import type { ConnState } from './transport';

// Imported after the mocks with a fresh module cache: in a full run another
// spec may already have loaded remotes.service against the real Tauri modules.
let RoutingTransport: typeof import('./transport-routing').RoutingTransport;
let REMOTE_LINK: typeof import('./remotes.service').REMOTE_LINK;
let RemotesService: typeof import('./remotes.service').RemotesService;
beforeAll(async () => {
  vi.resetModules();
  ({ RoutingTransport } = await import('./transport-routing'));
  ({ REMOTE_LINK, RemotesService } = await import('./remotes.service'));
});

class FakeLink {
  state = new BehaviorSubject<ConnState>('reconnecting');
  state$ = this.state;
  resync$ = new Subject<void>();
  failure: string | null = null;
  connected = false;
  closed = false;
  connect() {
    this.connected = true;
  }
  close() {
    this.closed = true;
  }
  async call() {
    return undefined;
  }
  async on() {
    return () => {};
  }
  async openPty() {
    return { gen: 1, write: async () => {}, resize: async () => {}, close: async () => {} };
  }
}

const box = { id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 };

function setup() {
  const links: FakeLink[] = [];
  const ports: [number, string][] = [];
  TestBed.configureTestingModule({
    providers: [
      { provide: RoutingTransport, useValue: new RoutingTransport(new FakeLink() as never) },
      {
        provide: REMOTE_LINK,
        useValue: (port: number, token: string) => {
          ports.push([port, token]);
          const l = new FakeLink();
          links.push(l);
          return l;
        },
      },
    ],
  });
  return { svc: TestBed.inject(RemotesService), router: TestBed.inject(RoutingTransport), links, ports };
}

describe('RemotesService', () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      return undefined;
    });
  });

  it('init loads the list and connects each remote through its tunnel port', async () => {
    const { svc, links, ports } = setup();
    await svc.init();
    expect(svc.remotes()).toEqual([box]);
    expect(ports).toEqual([[5555, 'tok']]);
    expect(links[0].connected).toBe(true);
    expect(svc.status()['r1']).toEqual({ state: 'reconnecting' });
    links[0].state.next('connected');
    expect(svc.status()['r1']).toEqual({ state: 'connected' });
  });

  it('the first connection asks the app to refetch, once', async () => {
    const { svc, router, links } = setup();
    const resync = vi.fn();
    router.resync$.subscribe(resync);
    await svc.init();
    links[0].state.next('connected');
    links[0].state.next('reconnecting');
    links[0].state.next('connected');
    expect(resync).toHaveBeenCalledTimes(1);
  });

  it('a failed tunnel or missing token shows on that remote only', async () => {
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      throw 'this remote\'s token is missing from the keychain';
    });
    const { svc, links } = setup();
    await svc.init();
    expect(svc.status()['r1']).toEqual({ state: 'offline', error: "this remote's token is missing from the keychain" });
    expect(links.length).toBe(0);
  });

  it('a refused handshake surfaces the daemon\'s message', async () => {
    const { svc, links } = setup();
    await svc.init();
    links[0].failure = 'daemon speaks protocol 2';
    links[0].state.next('offline');
    expect(svc.status()['r1']).toEqual({ state: 'offline', error: 'daemon speaks protocol 2' });
  });

  it('add sends the token to the backend and connects; remove closes the link and forgets it', async () => {
    const { svc, links } = setup();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remote_add') return box;
      if (cmd === 'remote_connect') return { port: 6000, token: 't' };
      return undefined;
    });
    await svc.add({ name: 'Box', sshHost: 'box', daemonPort: 7777 }, 's3cret');
    expect(invoke).toHaveBeenCalledWith('remote_add', { input: { name: 'Box', sshHost: 'box', daemonPort: 7777 }, token: 's3cret' });
    await vi.waitFor(() => expect(links.length).toBe(1));
    await svc.remove('r1');
    expect(invoke).toHaveBeenCalledWith('remote_remove', { id: 'r1' });
    expect(links[0].closed).toBe(true);
    expect(svc.remotes()).toEqual([]);
    expect(svc.status()['r1']).toBeUndefined();
  });

  it('update with no new token keeps the stored one and reconnects', async () => {
    const { svc, links } = setup();
    await svc.init();
    invoke.mockImplementation(async (cmd: unknown) => (cmd === 'remote_update' ? { ...box, sshHost: 'box2' } : cmd === 'remote_connect' ? { port: 1, token: 't' } : undefined));
    await svc.update('r1', { name: 'Box', sshHost: 'box2', daemonPort: 7777 });
    expect(invoke).toHaveBeenCalledWith('remote_update', { id: 'r1', input: { name: 'Box', sshHost: 'box2', daemonPort: 7777 }, token: null });
    expect(links[0].closed).toBe(true);
    await vi.waitFor(() => expect(links.length).toBe(2));
  });
});
