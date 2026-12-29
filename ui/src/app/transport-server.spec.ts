import { BehaviorSubject, Subject } from 'rxjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ConnState, PtyHandle, Transport } from './transport';
import { RoutingTransport } from './transport-routing';
import { APP_EVENTS, LocalTransport, ServerAddress, ServerTransport, StartError } from './transport-server';
import { WebSocketLike, WsTransport } from './transport-ws';

class Fake implements Transport {
  log: string[] = [];
  listeners = new Map<string, (d: unknown) => void>();
  readonly state = new BehaviorSubject<ConnState>('connected');
  readonly resync = new Subject<void>();
  readonly state$ = this.state.asObservable();
  readonly resync$ = this.resync.asObservable();
  async call<T>(method: string): Promise<T> {
    this.log.push(`call ${method}`);
    return method as T;
  }
  async on<T>(event: string, cb: (d: T) => void): Promise<() => void> {
    this.log.push(`on ${event}`);
    this.listeners.set(event, cb as (d: unknown) => void);
    return () => this.listeners.delete(event);
  }
  openSim() {
    this.log.push('sim');
    return { input: () => {}, size: () => {}, close: () => {} };
  }
  async openPty(agentId: string): Promise<PtyHandle> {
    this.log.push(`pty ${agentId}`);
    return { gen: 1, native: true, write: async () => {}, resize: async () => {}, close: async () => {} };
  }
}

class Socket implements WebSocketLike {
  binaryType = 'blob';
  readyState = 0;
  sent: Record<string, unknown>[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string | ArrayBuffer }) => void) | null = null;
  onclose: (() => void) | null = null;
  send(d: string) {
    this.sent.push(JSON.parse(d));
  }
  close() {
    this.drop();
  }
  drop() {
    this.readyState = 3;
    this.onclose?.();
  }
  text(o: object) {
    this.onmessage?.({ data: JSON.stringify(o) });
  }
  welcome() {
    this.readyState = 1;
    this.onopen?.();
    this.text({ type: 'welcome' });
  }
  refuse() {
    this.readyState = 1;
    this.onopen?.();
    this.text({ type: 'error', code: 'unauthorized', message: 'bad token' });
    this.drop();
  }
  of(type: string) {
    return this.sent.filter((f) => f['type'] === type);
  }
}

const tick = () => vi.advanceTimersByTimeAsync(0);

/** A LocalTransport whose `server_connection` answers are given by hand. */
function make() {
  const app = new Fake();
  const asks: { resolve: (a: ServerAddress | null) => void; reject: (e: unknown) => void }[] = [];
  const sockets: Socket[] = [];
  const t = new LocalTransport(
    app,
    () => new Promise((resolve, reject) => asks.push({ resolve, reject })),
    (a) =>
      new WsTransport({
        url: `ws://127.0.0.1:${a.port}`,
        token: a.token,
        holdInput: true,
        backoffMs: () => 100,
        socketFactory: () => {
          const s = new Socket();
          sockets.push(s);
          return s;
        },
      }),
  );
  const states: ConnState[] = [];
  let resyncs = 0;
  t.state$.subscribe((s) => states.push(s));
  t.resync$.subscribe(() => resyncs++);
  return { app, asks, sockets, t, states, resyncs: () => resyncs };
}

describe('ServerTransport', () => {
  it('sends app methods to the app, the rest to the server', async () => {
    const app = new Fake();
    const server = new Fake();
    const t = new ServerTransport(app, server);
    for (const m of ['voice_start', 'clipboard_write_text', 'remotes_list', 'get_state', 'ticket_create']) await t.call(m);
    await t.openPty('a1', 80, 24, () => {});
    expect(app.log).toEqual(['call voice_start', 'call clipboard_write_text', 'call remotes_list']);
    expect(server.log).toEqual(['call get_state', 'call ticket_create', 'pty a1']);
  });

  it('takes app events from the app, the rest from the server', async () => {
    const app = new Fake();
    const server = new Fake();
    const t = new ServerTransport(app, server);
    const events = ['focus-agent', 'open-ticket', 'update-available', 'voice:event', 'remote-claude-ended', 'agent-status', 'usage-changed'];
    for (const e of events) await t.on(e, () => {});
    expect([...APP_EVENTS]).toEqual(events.slice(0, 5));
    expect(app.log).toEqual(events.slice(0, 5).map((e) => `on ${e}`));
    expect(server.log).toEqual(['on agent-status', 'on usage-changed']);
  });

  it("drops the server's remote-banner but not a remote's", async () => {
    const server = new Fake();
    const router = new RoutingTransport(new ServerTransport(new Fake(), server));
    const remote = new Fake();
    router.addRemote('r1', remote);
    const got: unknown[] = [];
    await router.on('remote-banner', (e) => got.push(e));
    expect(server.log).toEqual([]);
    remote.listeners.get('remote-banner')!('hi');
    expect(got).toEqual(['hi']);
  });

  it("has the server's state and resync", () => {
    const server = new Fake();
    const t = new ServerTransport(new Fake(), server);
    expect(t.state$).toBe(server.state$);
    expect(t.resync$).toBe(server.resync$);
  });
});

describe('LocalTransport', () => {
  beforeEach(() => vi.useFakeTimers({ now: 10_000 }));
  afterEach(() => vi.useRealTimers());

  it('keeps the runtime in the app on null, with earlier calls in order', async () => {
    const m = make();
    const call = m.t.call('get_state');
    const sub = m.t.on('agent-status', () => {});
    const pty = m.t.openPty('a1', 80, 24, () => {});
    await tick();
    expect(m.app.log).toEqual([]);
    m.asks[0].resolve(null);
    await expect(call).resolves.toBe('get_state');
    await sub;
    await pty;
    expect(m.app.log).toEqual(['call get_state', 'on agent-status', 'pty a1']);
    void m.t.call('later');
    expect(m.app.log.at(-1)).toBe('call later'); // no extra tick
    expect(m.states.at(-1)).toBe('connected');
    expect(m.sockets).toEqual([]);
  });

  it('is reconnecting until the server is connected, then sends what waited', async () => {
    const m = make();
    const call = m.t.call('get_state');
    void m.t.on('focus-agent', () => {});
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    expect(m.states).toEqual(['reconnecting']);
    m.sockets[0].welcome();
    expect(m.states.at(-1)).toBe('connected');
    const [frame] = m.sockets[0].of('call');
    expect(frame['method']).toBe('get_state');
    m.sockets[0].text({ type: 'result', id: frame['id'], ok: 1 });
    await expect(call).resolves.toBe(1);
    expect(m.resyncs()).toBe(0);
  });

  it('rejects with the reason, asks again at most every 2 s, and recovers', async () => {
    const m = make();
    const waiting = expect(m.t.call('get_state')).rejects.toBe('no server');
    const got: unknown[] = [];
    const sub = m.t.on('agent-status', (e) => got.push(e));
    const appSub = m.t.on('focus-agent', () => {});
    m.asks[0].reject('no server');
    await waiting;
    await sub;
    await appSub;
    expect(m.states.at(-1)).toBe('offline');
    await expect(m.t.call('get_state')).rejects.toBe('no server');
    await m.t.on('acp-state', () => {});
    expect(m.asks.length).toBe(1);
    expect(m.app.log).toEqual(['on focus-agent']);

    await vi.advanceTimersByTimeAsync(2000);
    const again = m.t.call('get_state');
    void m.t.call('get_state');
    expect(m.asks.length).toBe(2);
    m.asks[1].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    expect(m.sockets[0].of('subscribe').length).toBe(1);
    await tick();
    expect(m.resyncs()).toBe(1);
    m.sockets[0].text({ type: 'event', event: 'agent-status', data: 'x' });
    expect(got).toEqual(['x']);
    m.sockets[0].text({ type: 'result', id: m.sockets[0].of('call')[0]['id'], ok: 2 });
    await expect(again).resolves.toBe(2);
    expect(m.app.log).toEqual(['on focus-agent']);
  });

  it('a_simulator_asked_for_before_the_server_is_known_opens_there', async () => {
    const m = make();
    const h = m.t.openSim('U1', 900, () => {});
    const gone = m.t.openSim('U2', 900, () => {});
    h.size(700);
    h.input({ t: 'home' });
    gone.close();
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    expect(m.sockets[0].of('sim_open')).toMatchObject([{ udid: 'U1', max_height: 700 }]);
    h.input({ t: 'rotate' });
    expect(m.sockets[0].of('sim_input')).toMatchObject([{ event: { t: 'rotate' } }]);
    h.close();
    expect(m.sockets[0].of('sim_close').length).toBe(1);
  });

  it('asks for open terminals again after a reconnect and resyncs once', async () => {
    const m = make();
    const pty = m.t.openPty('a1', 80, 24, () => {});
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    m.sockets[0].text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await pty;
    m.sockets[0].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    expect(m.sockets[1].of('pty_open').length).toBe(1);
    expect(m.resyncs()).toBe(1);
    expect(m.asks.length).toBe(1);
  });

  it('gets a new token when refused, keeping subscriptions and terminals', async () => {
    const m = make();
    const bytes: number[] = [];
    const got: unknown[] = [];
    const sub = m.t.on('agent-status', (e) => got.push(e));
    const gone = m.t.on('acp-state', (e) => got.push(e));
    void m.t.on('focus-agent', () => {});
    const opening = m.t.openPty('a1', 80, 24, (b) => bytes.push(...b));
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    await sub;
    (await gone)();
    m.sockets[0].welcome();
    m.sockets[0].text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    const handle = await opening;

    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].refuse();
    expect(m.states.at(-1)).toBe('reconnecting');
    const during = m.t.call('get_state');
    await handle.resize(100, 30);
    await tick();
    expect(m.asks.length).toBe(2);
    m.asks[1].resolve({ port: 47602, token: 'two' });
    await tick();
    const s = m.sockets[2];
    s.welcome();
    expect(s.sent[0]['token']).toBe('two');
    expect(s.of('subscribe').length).toBe(1);
    expect(s.of('pty_open')).toEqual([{ type: 'pty_open', id: 1, agent_id: 'a1', cols: 100, rows: 30, native: true }]);
    await tick();
    expect(m.resyncs()).toBe(1);

    s.text({ type: 'pty_opened', id: 1, generation: 1, native: true });
    await tick();
    expect(handle.gen).toBe(7);
    await handle.write('k');
    expect(s.of('pty_input')).toEqual([{ type: 'pty_input', id: 1, data: 'k' }]);
    s.onmessage?.({ data: new Uint8Array([0, 0, 0, 1, 65]).buffer });
    expect(bytes).toEqual([65]);
    s.text({ type: 'event', event: 'agent-status', data: 'x' });
    s.text({ type: 'event', event: 'acp-state', data: 'y' });
    expect(got).toEqual(['x']);
    expect(s.of('call').length).toBe(1);
    s.text({ type: 'result', id: s.of('call')[0]['id'], ok: 3 });
    await expect(during).resolves.toBe(3);
    await handle.close();
    expect(s.of('pty_close').length).toBe(1);
    expect(m.app.log).toEqual(['on focus-agent']);
  });

  it('spaces out asks when the new link is refused too', async () => {
    const m = make();
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].refuse();
    await vi.advanceTimersByTimeAsync(1999);
    expect(m.asks.length).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(m.asks.length).toBe(2);
  });

  it('keeps an unanswered open while the new address cannot be had', async () => {
    const m = make();
    const pty = m.t.openPty('a1', 80, 24, () => {});
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].refuse();
    await tick();
    m.asks[1].reject('no server');
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[2].resolve({ port: 47602, token: 'two' });
    await tick();
    m.sockets[1].welcome();
    m.sockets[1].text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await expect(pty).resolves.toMatchObject({ gen: 7 });
  });

  it('holds opens made while the server is down until it is back', async () => {
    const m = make();
    const before = m.t.openPty('a1', 80, 24, () => {});
    m.asks[0].reject('no server');
    await tick();
    const after = m.t.openPty('a2', 80, 24, () => {});
    const settled = vi.fn();
    void Promise.race([before, after]).then(settled, settled);
    await tick();
    expect(settled).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[1].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    expect(m.sockets[0].of('pty_open').map((f) => f['agent_id'])).toEqual(['a1', 'a2']);
    m.sockets[0].text({ type: 'pty_opened', id: 1, generation: 1, native: true });
    m.sockets[0].text({ type: 'pty_opened', id: 2, generation: 2, native: true });
    await expect(before).resolves.toMatchObject({ gen: 1 });
    await expect(after).resolves.toMatchObject({ gen: 2 });
  });

  it('never opens a terminal closed while it waited', async () => {
    const m = make();
    let open = true;
    const held = m.t.openPty('a1', 80, 24, () => {}, () => open).catch(() => 'dropped');
    m.asks[0].reject('no server');
    await tick();
    open = false;
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[1].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    await expect(held).resolves.toBe('dropped');
    expect(m.sockets[0].of('pty_open')).toEqual([]);
  });

  it('never opens a terminal closed while the link had it unanswered', async () => {
    const m = make();
    let open = true;
    const held = m.t.openPty('a1', 80, 24, () => {}, () => open).catch(() => 'dropped');
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].refuse();
    await tick();
    open = false;
    m.asks[1].resolve({ port: 47602, token: 'two' });
    await tick();
    m.sockets[1].welcome();
    await expect(held).resolves.toBe('dropped');
    expect(m.sockets[1].of('pty_open')).toEqual([]);
  });

  it('sends app methods to the app while the server is down', async () => {
    const m = make();
    m.asks[0].reject('no server');
    await tick();
    for (const method of ['app_version', 'app_flavor', 'update_available']) {
      await expect(m.t.call(method)).resolves.toBe(method);
    }
    await expect(m.t.call('get_state')).rejects.toBe('no server');
  });

  it('uses the app after all when a later ask says this is not a client, and resyncs once', async () => {
    const m = make();
    const got: unknown[] = [];
    m.asks[0].reject('not ready');
    await tick();
    const pty = m.t.openPty('a1', 80, 24, () => {});
    await m.t.on('agent-status', (e) => got.push(e));
    const off = await m.t.on('acp-state', (e) => got.push(e));
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[1].resolve(null);
    await tick();
    await expect(pty).resolves.toMatchObject({ gen: 1 });
    expect(m.states.at(-1)).toBe('connected');
    expect(m.resyncs()).toBe(1);
    await expect(m.t.call('get_state')).resolves.toBe('get_state');
    m.app.listeners.get('agent-status')!('x');
    expect(got).toEqual(['x']);
    off();
    expect(m.app.listeners.has('acp-state')).toBe(false);
    await m.t.on('usage-changed', () => {});
    expect(m.app.log.at(-1)).toBe('on usage-changed');
    await vi.advanceTimersByTimeAsync(10_000);
    expect(m.asks.length).toBe(2);
    expect(m.resyncs()).toBe(1);
  });

  it('recovers once when the server drops again during a recovery', async () => {
    const m = make();
    m.asks[0].reject('no server');
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[1].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].drop(); // before its welcome
    expect(m.resyncs()).toBe(0);
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    await tick();
    expect(m.resyncs()).toBe(1);
    m.sockets[1].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[2].welcome();
    await tick();
    expect(m.resyncs()).toBe(2); // one per recovery
    expect(m.asks.length).toBe(2);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('recovers_by_itself_after_a_failed_ask', async () => {
    const m = make();
    m.asks[0].reject('no server');
    await vi.advanceTimersByTimeAsync(1999);
    expect(m.asks.length).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(m.asks.length).toBe(2);
    m.asks[1].reject('still the old server'); // no error is final
    await vi.advanceTimersByTimeAsync(2000);
    expect(m.asks.length).toBe(3);
    m.asks[2].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    await tick();
    expect(m.resyncs()).toBe(1);
    expect(m.states.at(-1)).toBe('connected');
    await vi.advanceTimersByTimeAsync(10_000);
    expect(m.asks.length).toBe(3);
    expect(m.resyncs()).toBe(1);
  });

  it('runs one ask loop however many callers come', async () => {
    const m = make();
    m.asks[0].reject('no server');
    await tick();
    for (let i = 0; i < 3; i++) {
      await vi.advanceTimersByTimeAsync(2000);
      // Callers during an ask wait for it; between asks they get the reason.
      const during = expect(m.t.call('get_state')).rejects.toBe('no server');
      m.asks.at(-1)!.reject('no server');
      await during;
      void m.t.on('agent-status', () => {});
      await expect(m.t.call('get_state')).rejects.toBe('no server');
    }
    expect(m.asks.length).toBe(4);
    expect(vi.getTimerCount()).toBe(1);
  });

  it('keeps asking for a new address when that fails', async () => {
    const m = make();
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].refuse();
    await tick();
    m.asks[1].reject('no server');
    await vi.advanceTimersByTimeAsync(2000);
    expect(m.asks.length).toBe(3);
    m.asks[2].resolve({ port: 47602, token: 'two' });
    await tick();
    m.sockets[2].welcome();
    await tick();
    expect(m.resyncs()).toBe(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('never falls back to the app once in client mode', async () => {
    const m = make();
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].refuse();
    await tick();
    const call = expect(m.t.call('get_state')).rejects.toContain('server');
    m.asks[1].resolve(null);
    await call;
    expect(m.app.log).toEqual([]);
  });

  /** Open terminals `a1`.. on a first link, then have the server refuse it. */
  async function relinking(natives: boolean[]) {
    const m = make();
    const bytes: number[][] = natives.map(() => []);
    const opening = natives.map((_, i) => m.t.openPty(`a${i + 1}`, 80, 24, (b) => bytes[i].push(...b)));
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].welcome();
    natives.forEach((native, i) => m.sockets[0].text({ type: 'pty_opened', id: i + 1, generation: i + 1, native }));
    const handles = await Promise.all(opening);
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].refuse();
    await tick();
    /** The server answers with its new token and welcomes. */
    const back = async () => {
      m.asks[1].resolve({ port: 47602, token: 'two' });
      await tick();
      const s = m.sockets.at(-1)!;
      s.welcome();
      await tick();
      return s;
    };
    return { ...m, handles, bytes, back };
  }
  const output = (s: Socket, id: number, byte: number) => s.onmessage?.({ data: new Uint8Array([0, 0, 0, id, byte]).buffer });

  it('leaves nothing open for a terminal closed while it is reopened', async () => {
    const m = await relinking([true]);
    const s = await m.back();
    expect(s.of('pty_open').length).toBe(1);
    await m.handles[0].close();
    s.text({ type: 'pty_opened', id: 1, generation: 9, native: true });
    await tick();
    output(s, 1, 65);
    expect(s.of('pty_close').length).toBe(1);
    expect(m.bytes[0]).toEqual([]);
    s.drop();
    await vi.advanceTimersByTimeAsync(100);
    const next = m.sockets.at(-1)!;
    next.welcome();
    expect(next.of('pty_open')).toEqual([]);
  });

  it('does not subscribe again what was unsubscribed during a relink', async () => {
    const m = make();
    const got: unknown[] = [];
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    const off = await m.t.on('agent-status', (e) => got.push(e));
    m.sockets[0].welcome();
    await vi.advanceTimersByTimeAsync(3000);
    m.sockets[0].drop();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].refuse();
    await tick();
    off();
    m.asks[1].resolve({ port: 47602, token: 'two' });
    await tick();
    m.sockets[2].welcome();
    m.sockets[2].text({ type: 'event', event: 'agent-status', data: 'x' });
    expect(got).toEqual([]);
  });

  it('keeps the other terminals when one is refused on a relink', async () => {
    const m = await relinking([true, true, true]);
    const s = await m.back();
    s.text({ type: 'error', id: null, code: 'pty_failed', message: 'unknown agent a1' });
    s.text({ type: 'pty_opened', id: 2, generation: 8, native: true });
    s.text({ type: 'pty_opened', id: 3, generation: 9, native: true });
    await tick();
    for (const i of [1, 2]) {
      output(s, i + 1, 65);
      await m.handles[i].write('k');
      expect(m.bytes[i]).toEqual([65]);
    }
    expect(s.of('pty_input').map((f) => f['id'])).toEqual([2, 3]);
  });

  it('asks for the same kind of stream over a relink', async () => {
    const m = await relinking([false]);
    const s = await m.back();
    expect(s.of('pty_open')[0]['native']).toBe(false);
  });

  it('resyncs once when the first socket drops before its welcome', async () => {
    const m = make();
    const call = expect(m.t.call('get_state')).rejects.toBe('not connected');
    m.asks[0].resolve({ port: 47602, token: 'one' });
    await tick();
    m.sockets[0].drop();
    await call;
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    await tick();
    expect(m.resyncs()).toBe(1);
  });
});

describe('LocalTransport start errors', () => {
  beforeEach(() => vi.useFakeTimers({ now: 10_000 }));
  afterEach(() => vi.useRealTimers());

  const older = { code: 'older', message: 'old server', app: '2', server: '1', port: 4, program: null, log: ['l'] };

  function watched() {
    const m = make();
    const errors: (StartError | null)[] = [];
    m.t.startError$.subscribe((e) => errors.push(e));
    return { ...m, errors };
  }

  it('a rejected ask is a start error', async () => {
    const m = watched();
    m.asks[0].reject(older);
    await tick();
    expect(m.errors.at(-1)).toEqual(older);
    await expect(m.t.call('get_state')).rejects.toBe('old server');
  });

  it('it clears when the server answers', async () => {
    const m = watched();
    m.asks[0].reject(older);
    await tick();
    await vi.advanceTimersByTimeAsync(2000);
    m.asks[1].resolve({ port: 1, token: 't' });
    await tick();
    expect(m.errors.at(-1)).not.toBeNull();
    m.sockets[0].welcome();
    expect(m.errors.at(-1)).toBeNull();
  });

  it('retry asks at once', async () => {
    const m = watched();
    m.asks[0].reject(older);
    await tick();
    m.t.retry();
    await tick();
    expect(m.app.log).toEqual(['call server_retry']);
    expect(m.asks.length).toBe(2);
    // The ask that was due is not made as well.
    await vi.advanceTimersByTimeAsync(5000);
    expect(m.asks.length).toBe(2);
  });

  /** Connected, dropped, and "Try again" pressed: its ask is `asks[1]`. */
  async function retried() {
    const m = watched();
    m.asks[0].resolve({ port: 1, token: 't' });
    await tick();
    m.sockets[0].welcome();
    m.sockets[0].drop();
    m.t.retry();
    await tick();
    expect(m.asks.length).toBe(2);
    return m;
  }

  it('a late address leaves a link that came back by itself, and its calls, alone', async () => {
    const m = await retried();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    const call = m.t.call('get_state');
    m.asks[1].resolve({ port: 2, token: 'u' });
    await tick();
    expect(m.sockets.length).toBe(2);
    m.sockets[1].text({ type: 'result', id: m.sockets[1].of('call')[0]['id'], ok: 'state' });
    await expect(call).resolves.toBe('state');
    expect(m.states.at(-1)).toBe('connected');
  });

  it('a late rejection does not fail a link that came back by itself', async () => {
    const m = await retried();
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    m.asks[1].reject(older);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(m.states.at(-1)).toBe('connected');
    expect(m.errors.at(-1)).toBeNull();
    expect(m.asks.length).toBe(2);
  });

  it('a link that comes back cancels the ask that was due', async () => {
    const m = await retried();
    m.asks[1].reject(older);
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(m.asks.length).toBe(2);
    expect(m.sockets.length).toBe(2);
    expect(m.errors.at(-1)).toBeNull();
  });

  it('retry asks nothing when the link is back before the install is done', async () => {
    const m = watched();
    m.asks[0].resolve({ port: 1, token: 't' });
    await tick();
    m.sockets[0].welcome();
    m.t.retry();
    await tick();
    expect(m.asks.length).toBe(1);
  });

  it('given up on a lost link, it asks why, and only once', async () => {
    const m = watched();
    m.asks[0].resolve({ port: 1, token: 't' });
    await tick();
    m.sockets[0].welcome();
    m.sockets[0].drop();
    m.t.giveUp();
    m.t.giveUp();
    expect(m.asks.length).toBe(2);
    expect(m.app.log).toEqual([]);
    m.asks[1].reject({ ...older, code: 'off' });
    await tick();
    expect(m.errors.at(-1)).toEqual({ ...older, code: 'off' });
    // The reason is known: showing its card asks nothing more.
    m.t.giveUp();
    expect(m.asks.length).toBe(2);
  });

  it('an unknown rejection is code none', async () => {
    const m = watched();
    m.asks[0].reject('the server is not there');
    await tick();
    expect(m.errors.at(-1)).toEqual({ code: 'none', message: 'the server is not there', app: '', server: null, port: 0, program: null, log: [] });
  });

  it('is away only as a client whose link is down', async () => {
    const m = make();
    expect(m.t.away).toBe(false);
    m.asks[0].resolve({ port: 1, token: 't' });
    await tick();
    expect(m.t.away).toBe(true);
    m.sockets[0].welcome();
    expect(m.t.away).toBe(false);
  });

  it('holds a prompt sent while the server is asked for again, and fails it when given up', async () => {
    const m = make();
    m.asks[0].resolve({ port: 1, token: 't' });
    await tick();
    m.sockets[0].welcome();
    m.sockets[0].refuse();
    let failed: unknown = null;
    m.t.call('acp_prompt', { agentId: 'a', text: 'hi' }).catch((e) => (failed = e));
    await vi.advanceTimersByTimeAsync(12_000);
    expect(failed).toBeNull();
    m.t.giveUp();
    await tick();
    expect(failed).toBe('not connected');
  });
});

describe('typing while reconnecting', () => {
  beforeEach(() => vi.useFakeTimers({ now: 10_000 }));
  afterEach(() => vi.useRealTimers());

  async function open(holdInput = true, session: string | undefined = 's1') {
    const sockets: Socket[] = [];
    const t = new WsTransport({
      url: 'ws://x',
      token: 't',
      holdInput,
      backoffMs: () => 100,
      socketFactory: () => {
        const s = new Socket();
        sockets.push(s);
        return s;
      },
    });
    t.connect();
    sockets[0].welcome();
    const resyncs: number[] = [];
    t.resync$.subscribe(() => resyncs.push(sockets.at(-1)!.sent.length));
    const h = t.openPty('a1', 80, 24, () => {});
    sockets[0].text({ type: 'pty_opened', id: 1, generation: 1, session });
    const pty = await h;
    /** Drop the link and come back up to the welcome. */
    const reconnect = async () => {
      sockets.at(-1)!.drop();
      await vi.advanceTimersByTimeAsync(100);
      return sockets.at(-1)!;
    };
    const opened = (s: Socket, now: string | undefined = session) => s.text({ type: 'pty_opened', id: 1, generation: 2, session: now });
    const input = (s: Socket) => s.of('pty_input').map((f) => f['data']);
    return { t, sockets, pty, reconnect, opened, input, resyncs };
  }

  it('keys typed while reconnecting arrive in order after pty_opened', async () => {
    const m = await open();
    m.sockets[0].drop();
    await m.pty.write('a');
    await vi.advanceTimersByTimeAsync(100);
    await m.pty.write('b');
    m.sockets[1].welcome();
    await m.pty.write('c');
    expect(m.input(m.sockets[1])).toEqual([]);
    m.opened(m.sockets[1]);
    await m.pty.write('d');
    expect(m.input(m.sockets[1])).toEqual(['a', 'b', 'c', 'd']);
    expect(m.sockets[1].sent.map((f) => f['type']).indexOf('pty_open')).toBeLessThan(m.sockets[1].sent.map((f) => f['type']).indexOf('pty_input'));
  });

  it.each([
    ['another session', 's1', 's2'],
    ['a server that stopped saying', 's1', null],
    ['a server that never said', null, null],
    ['a server that says it only now', null, 's1'],
  ])('they are dropped for %s', async (_, before, after) => {
    const m = await open(true, before as string);
    m.sockets[0].drop();
    await m.pty.write('rm -rf\r');
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    m.opened(m.sockets[1], after as string);
    await m.pty.write('x');
    expect(m.input(m.sockets[1])).toEqual(['x']);
    // What is typed at the next drop is compared with the session opened last.
    const again = await m.reconnect();
    await m.pty.write('y');
    again.welcome();
    m.opened(again, after as string);
    expect(m.input(again)).toEqual(after ? ['y'] : []);
  });

  it('holds 64 KiB and no more, with no gaps', async () => {
    const m = await open();
    m.sockets[0].drop();
    await m.pty.write('x'.repeat(64 * 1024 - 1));
    await m.pty.write('é');
    await m.pty.write('y');
    await vi.advanceTimersByTimeAsync(100);
    m.sockets[1].welcome();
    m.opened(m.sockets[1]);
    expect(m.input(m.sockets[1]).map((d) => String(d).length)).toEqual([64 * 1024 - 1]);
  });

  it.each(['pane-restarted', 'pane-exited'])('they are dropped on %s for the agent', async (event) => {
    const m = await open();
    m.sockets[0].drop();
    await m.pty.write('rm -rf\r');
    await vi.advanceTimersByTimeAsync(100);
    const s = m.sockets[1];
    s.welcome();
    s.text({ type: 'event', event, data: { agentId: 'a1' } });
    m.opened(s);
    expect(m.input(s)).toEqual([]);
  });

  it('they are dropped when the terminal ended', async () => {
    const m = await open();
    m.sockets[0].drop();
    await m.pty.write('a');
    await vi.advanceTimersByTimeAsync(100);
    const s = m.sockets[1];
    s.welcome();
    s.text({ type: 'pty_closed', id: 1 });
    m.opened(s);
    expect(m.input(s)).toEqual([]);
  });

  it('they are dropped, and no more held, when the link is given up', async () => {
    const m = await open();
    m.sockets[0].drop();
    await m.pty.write('a');
    m.t.dropHeld();
    await expect(m.pty.write('b')).rejects.toThrow('not connected');
    await vi.advanceTimersByTimeAsync(100);
    const s = m.sockets[1];
    s.welcome();
    m.opened(s);
    expect(m.input(s)).toEqual([]);
    // Back up: the next drop holds again.
    const again = await m.reconnect();
    await m.pty.write('c');
    again.welcome();
    m.opened(again);
    expect(m.input(again)).toEqual(['c']);
  });

  it('a prompt made while down is sent after the resync', async () => {
    const m = await open();
    m.sockets[0].drop();
    const sent = m.t.call('acp_prompt', { agentId: 'a1', text: 'hi' });
    await vi.advanceTimersByTimeAsync(100);
    const s = m.sockets[1];
    s.welcome();
    const calls = s.of('call');
    expect(calls.map((f) => f['method'])).toEqual(['acp_prompt']);
    expect(m.resyncs[0]).toBeLessThanOrEqual(s.sent.indexOf(calls[0]));
    s.text({ type: 'result', id: calls[0]['id'], ok: null });
    await expect(sent).resolves.toBeNull();
  });

  it('other calls made while down are not held', async () => {
    const m = await open();
    m.sockets[0].drop();
    await expect(m.t.call('create_agent')).rejects.toBe('not connected');
  });

  it('a sent prompt is never sent twice', async () => {
    const m = await open();
    let failed: unknown = null;
    m.t.call('acp_prompt', { agentId: 'a1', text: 'hi' }).catch((e) => (failed = e));
    const s = await m.reconnect();
    s.welcome();
    await tick();
    expect(failed).toBe('connection lost');
    expect(s.of('call')).toEqual([]);
  });

  it('a remote holds nothing', async () => {
    const m = await open(false);
    m.sockets[0].drop();
    await expect(m.pty.write('a')).rejects.toThrow('not connected');
    await expect(m.t.call('acp_prompt', { agentId: 'a1', text: 'hi' })).rejects.toBe('not connected');
    await vi.advanceTimersByTimeAsync(100);
    const s = m.sockets[1];
    s.welcome();
    m.opened(s);
    expect(m.input(s)).toEqual([]);
    expect(s.of('call')).toEqual([]);
  });
});
