import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ConnState } from './transport';
import { SimMsg } from './sim/sim-wire';
import { WsTransport, WebSocketLike } from './transport-ws';

class FakeSocket implements WebSocketLike {
  static all: FakeSocket[] = [];
  binaryType = 'blob';
  readyState = 0;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string | ArrayBuffer }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(public url: string) {
    FakeSocket.all.push(this);
  }
  send(d: string) {
    this.sent.push(d);
  }
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
  // helpers
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  text(o: object) {
    this.onmessage?.({ data: JSON.stringify(o) });
  }
  bytes(id: number, ...b: number[]) {
    const buf = new Uint8Array(4 + b.length);
    new DataView(buf.buffer).setUint32(0, id);
    buf.set(b, 4);
    this.onmessage?.({ data: buf.buffer });
  }
  drop() {
    this.readyState = 3;
    this.onclose?.();
  }
  frames() {
    return this.sent.map((s) => JSON.parse(s));
  }
}

const welcome = { type: 'welcome', protocol: 1, daemon_version: '9' };

function make(extra: object = {}) {
  FakeSocket.all = [];
  const t = new WsTransport({
    url: 'ws://127.0.0.1:1',
    token: 'tok',
    socketFactory: (u) => new FakeSocket(u),
    backoffMs: (n) => 100 * 2 ** n,
    ...extra,
  });
  return t;
}
const sock = (i = -1) => FakeSocket.all.at(i)!;
async function ready(t: WsTransport) {
  t.connect();
  sock().open();
  sock().text(welcome);
  await Promise.resolve();
}

describe('WsTransport', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('says whether the window is in front, only while the link is up', async () => {
    const t = make();
    t.connect();
    t.setActive(true);
    sock().open();
    sock().text(welcome);
    t.setActive(true);
    t.setActive(false);
    expect(sock().frames().filter((f) => f.type === 'app_active')).toEqual([
      { type: 'app_active', active: true },
      { type: 'app_active', active: false },
    ]);
  });

  it('says hello with the protocol and token, and holds calls until welcome', async () => {
    const t = make();
    t.connect();
    const p = t.call<string>('app_thing', { a: 1 });
    sock().open();
    expect(sock().frames()).toEqual([{ type: 'hello', protocol: 1, token: 'tok', client: 'hmux-app' }]);
    sock().text(welcome);
    await Promise.resolve();
    const call = sock().frames()[1];
    expect(call).toEqual({ type: 'call', id: expect.any(Number), method: 'app_thing', args: { a: 1 } });
    sock().text({ type: 'result', id: call.id, ok: 'fine' });
    await expect(p).resolves.toBe('fine');
  });

  it('rejects a failed call with its message', async () => {
    const t = make();
    await ready(t);
    const p = t.call('x');
    sock().text({ type: 'error', id: sock().frames()[1].id, code: 'failed', message: 'nope' });
    await expect(p).rejects.toBe('nope');
  });

  it('a version mismatch surfaces the server message and does not retry', async () => {
    const t = make();
    const states: ConnState[] = [];
    t.state$.subscribe((s) => states.push(s));
    t.connect();
    const p = t.call('x');
    sock().open();
    sock().text({ type: 'error', id: null, code: 'protocol_mismatch', message: 'daemon speaks protocol 2' });
    sock().drop();
    await expect(p).rejects.toBe('daemon speaks protocol 2');
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all.length).toBe(1);
    expect(states.at(-1)).toBe('offline');
    await expect(t.call('y')).rejects.toBe('daemon speaks protocol 2');
  });

  it('subscribes once and fans events out until unlistened', async () => {
    const t = make();
    await ready(t);
    const a = vi.fn();
    const b = vi.fn();
    const offA = await t.on('acp-blocks', a);
    await t.on('acp-blocks', b);
    expect(sock().frames().filter((f) => f.type === 'subscribe').length).toBe(1);
    sock().text({ type: 'event', event: 'acp-blocks', data: { n: 1 } });
    offA();
    sock().text({ type: 'event', event: 'acp-blocks', data: { n: 2 } });
    expect(a.mock.calls).toEqual([[{ n: 1 }]]);
    expect(b.mock.calls).toEqual([[{ n: 1 }], [{ n: 2 }]]);
  });

  it('a listener that throws does not keep the event from the others', async () => {
    const t = make();
    await ready(t);
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const after = vi.fn();
    await t.on('acp-state', () => {
      throw new Error('bad payload');
    });
    await t.on('acp-state', after);
    expect(() => sock().text({ type: 'event', event: 'acp-state', data: { n: 1 } })).not.toThrow();
    expect(after).toHaveBeenCalledWith({ n: 1 });
    expect(logged).toHaveBeenCalled();
    logged.mockRestore();
  });

  it('reconnects with growing backoff, re-subscribes and signals a resync', async () => {
    const t = make();
    const states: ConnState[] = [];
    t.state$.subscribe((s) => states.push(s));
    const resync = vi.fn();
    t.resync$.subscribe(resync);
    await ready(t);
    await t.on('e', vi.fn());
    const inflight = t.call('slow');
    sock().drop();
    await expect(inflight).rejects.toBe('connection lost');
    expect(states.at(-1)).toBe('reconnecting');
    vi.advanceTimersByTime(99);
    expect(FakeSocket.all.length).toBe(1);
    vi.advanceTimersByTime(1);
    expect(FakeSocket.all.length).toBe(2);
    sock().drop(); // second attempt fails before opening: wait longer
    vi.advanceTimersByTime(199);
    expect(FakeSocket.all.length).toBe(2);
    vi.advanceTimersByTime(1);
    expect(FakeSocket.all.length).toBe(3);
    sock().open();
    sock().text(welcome);
    await Promise.resolve();
    expect(sock().frames().map((f) => f.type)).toEqual(['hello', 'subscribe']);
    expect(states.at(-1)).toBe('connected');
    expect(resync).toHaveBeenCalledTimes(1);
  });

  it('delivers terminal bytes once and in order across a reconnect', async () => {
    const t = make();
    await ready(t);
    const got: number[] = [];
    const p = t.openPty('a1', 80, 24, (b) => got.push(...b));
    const open = sock().frames().find((f) => f.type === 'pty_open');
    expect(open).toEqual({ type: 'pty_open', id: expect.any(Number), agent_id: 'a1', cols: 80, rows: 24, native: true });
    sock().text({ type: 'pty_opened', id: open.id, generation: 7, native: true });
    const h = await p;
    expect(h.gen).toBe(7);
    sock().bytes(open.id, 1, 2);
    const old = sock();
    old.drop();
    old.bytes(open.id, 99); // a late frame from the dead socket is ignored
    vi.advanceTimersByTime(100);
    sock().open();
    sock().text(welcome);
    await Promise.resolve();
    const reopen = sock().frames().find((f) => f.type === 'pty_open');
    expect(reopen.id).toBe(open.id);
    sock().text({ type: 'pty_opened', id: open.id, generation: 8 });
    sock().bytes(open.id, 3, 4);
    expect(got).toEqual([1, 2, 3, 4]);
    await h.write('ls\n');
    await h.resize(100, 30);
    await h.close();
    expect(sock().frames().slice(-3)).toEqual([
      { type: 'pty_input', id: open.id, data: 'ls\n' },
      { type: 'pty_resize', id: open.id, cols: 100, rows: 30 },
      { type: 'pty_close', id: open.id },
    ]);
  });

  it('a terminal write while the link is down rejects instead of vanishing', async () => {
    const t = make();
    await ready(t);
    const p = t.openPty('a1', 80, 24, () => {});
    const open = sock().frames().find((f) => f.type === 'pty_open');
    sock().text({ type: 'pty_opened', id: open.id, generation: 7 });
    const h = await p;
    sock().drop();
    await expect(h.write('x')).rejects.toBeTruthy();
  });

  it('a_daemon_that_does_not_say_is_classic', async () => {
    const t = make();
    await ready(t);
    const p = t.openPty('a1', 80, 24, () => {});
    const open = sock().frames().find((f) => f.type === 'pty_open');
    sock().text({ type: 'pty_opened', id: open.id, generation: 7 });
    expect((await p).native).toBe(false);
  });

  it('asks_for_the_same_kind_again_after_a_reconnect', async () => {
    const t = make();
    await ready(t);
    for (const native of [true, false]) {
      const p = t.openPty('a1', 80, 24, () => {});
      const open = sock().frames().filter((f) => f.type === 'pty_open').at(-1);
      expect(open.native).toBe(true);
      sock().text({ type: 'pty_opened', id: open.id, generation: 7, native });
      const h = await p;
      expect(h.native).toBe(native);
      sock().drop();
      vi.advanceTimersByTime(100);
      sock().open();
      sock().text(welcome);
      await Promise.resolve();
      expect(sock().frames().find((f) => f.type === 'pty_open' && f.id === open.id).native).toBe(native);
      sock().text({ type: 'pty_opened', id: open.id, generation: 8, native });
      await h.write('\xb0', true);
      expect(sock().frames().at(-1)).toEqual({ type: 'pty_input', id: open.id, data: '\xb0', binary: true });
      await h.close();
    }
  });

  it('only a refused handshake is permanent: too_slow reconnects', async () => {
    const t = make();
    const states: ConnState[] = [];
    t.state$.subscribe((s) => states.push(s));
    await ready(t);
    sock().text({ type: 'error', id: null, code: 'too_slow', message: 'client is not reading fast enough' });
    sock().drop();
    expect(states.at(-1)).toBe('reconnecting');
    expect(t.failure).toBeNull();
    vi.advanceTimersByTime(100);
    expect(FakeSocket.all.length).toBe(2);
    sock().open();
    sock().text(welcome);
    await Promise.resolve();
    expect(states.at(-1)).toBe('connected');
  });

  it('a failed terminal attach rejects that open and leaves the link up', async () => {
    const t = make();
    const states: ConnState[] = [];
    t.state$.subscribe((s) => states.push(s));
    await ready(t);
    const p = t.openPty('gone', 80, 24, () => {});
    sock().text({ type: 'error', id: null, code: 'pty_failed', message: 'unknown agent gone' });
    await expect(p).rejects.toBe('unknown agent gone');
    expect(states.at(-1)).toBe('connected');
    await expect(Promise.race([t.call('x'), Promise.resolve('sent')])).resolves.toBe('sent');
    expect(sock().frames().at(-1).method).toBe('x');
  });

  const refuse = (id: number, stream?: number) =>
    sock().text({ type: 'error', id: null, code: 'pty_failed', message: `no ${id}`, ...(stream ? { stream } : {}) });
  const asked = () => sock().frames().filter((f) => f.type === 'pty_open').map((f) => f.id);
  async function reconnect() {
    sock().drop();
    await vi.advanceTimersByTimeAsync(100);
    sock().open();
    sock().text(welcome);
    await Promise.resolve();
  }

  it('tells the pane why when a terminal is refused after a reconnect', async () => {
    const t = make();
    await ready(t);
    const exited: unknown[] = [];
    await t.on('pane-exited', (e) => exited.push(e));
    const p = t.openPty('a1', 80, 24, () => {});
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await p;
    await reconnect();
    refuse(1, 1);
    expect(exited).toEqual([{ agentId: 'a1', message: 'no 1' }]);
  });

  it('ignores a late refusal for a closed terminal', async () => {
    const t = make();
    await ready(t);
    const exited: unknown[] = [];
    await t.on('pane-exited', (e) => exited.push(e));
    const p = t.openPty('a1', 80, 24, () => {});
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    const handle = await p;
    const other = t.openPty('a2', 80, 24, () => {});
    await handle.close();
    refuse(1, 1);
    sock().text({ type: 'pty_opened', id: 2, generation: 8, native: true });
    await expect(other).resolves.toMatchObject({ gen: 8 });
    expect(exited).toEqual([]);
  });

  it('fails only the refused open when two are waiting', async () => {
    const t = make();
    await ready(t);
    const first = t.openPty('a1', 80, 24, () => {});
    const second = t.openPty('a2', 80, 24, () => {});
    const outcome = first.then((h) => h.gen, (e) => e);
    refuse(2, 2);
    await expect(second).rejects.toBe('no 2');
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await expect(outcome).resolves.toBe(7);
  });

  it('rejects all waiting opens when an older daemon does not name the stream', async () => {
    const t = make();
    await ready(t);
    const opens = [t.openPty('a1', 80, 24, () => {}), t.openPty('a2', 80, 24, () => {})];
    const all = Promise.all(opens.map((p) => expect(p).rejects.toBe('no 2')));
    refuse(2);
    await all;
  });

  it('does not ask again for a terminal refused after a reconnect', async () => {
    const t = make();
    await ready(t);
    const opens = [t.openPty('a1', 80, 24, () => {}), t.openPty('a2', 80, 24, () => {})];
    for (const id of [1, 2]) sock().text({ type: 'pty_opened', id, generation: id, native: true });
    await Promise.all(opens);
    await reconnect();
    refuse(1, 1);
    await reconnect(); // the second one's answer never came: still asked for
    expect(asked()).toEqual([2]);
    void t.openPty('a1', 80, 24, () => {}); // opened again by the user
    expect(asked()).toEqual([2, 3]);
  });

  it('keeps an open terminal when only its input fails', async () => {
    const t = make();
    await ready(t);
    const p = t.openPty('a1', 80, 24, () => {});
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await p;
    refuse(1, 1);
    await reconnect();
    expect(asked()).toEqual([1]);
  });

  it('calls wait for the first connection but give up after a while', async () => {
    const t = make();
    t.connect();
    const p = t.call('x');
    const outcome = p.then(() => 'ok', (e) => e);
    vi.advanceTimersByTime(9_999);
    await Promise.resolve();
    sock().open(); // still no welcome
    vi.advanceTimersByTime(2);
    await expect(outcome).resolves.toBe('connection timed out');
  });

  it('once a link has dropped, a call fails at once instead of queueing for hours', async () => {
    const t = make();
    await ready(t);
    sock().drop();
    await expect(t.call('git_push')).rejects.toBe('not connected');
    vi.advanceTimersByTime(100);
    sock().open();
    sock().text(welcome);
    await Promise.resolve();
    expect(sock().frames().map((f) => f.type)).toEqual(['hello']);
  });

  it('relinks to a new address after a refusal, keeping terminals and subscriptions', async () => {
    const t = make();
    await ready(t);
    const seen = vi.fn();
    const resync = vi.fn();
    t.resync$.subscribe(resync);
    await t.on('acp-blocks', seen);
    const opening = t.openPty('a1', 80, 24, () => {});
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: false });
    await opening;
    sock().text({ type: 'error', id: null, code: 'unauthorized', message: 'bad token' });
    t.relink({ url: 'ws://127.0.0.1:2', token: 'new' });
    expect(t.failure).toBeNull();
    const call = t.call('x'); // waits for the new link
    expect(sock().url).toBe('ws://127.0.0.1:2');
    sock().open();
    sock().text(welcome);
    expect(sock().frames()).toEqual([
      { type: 'hello', protocol: 1, token: 'new', client: 'hmux-app' },
      { type: 'subscribe' },
      { type: 'pty_open', id: 1, agent_id: 'a1', cols: 80, rows: 24, native: false },
      { type: 'call', id: expect.any(Number), method: 'x', args: {} },
    ]);
    expect(resync).toHaveBeenCalledTimes(1);
    sock().text({ type: 'event', event: 'acp-blocks', data: 1 });
    expect(seen).toHaveBeenCalledWith(1);
    sock().text({ type: 'result', id: sock().frames()[3].id, ok: 2 });
    await expect(call).resolves.toBe(2);
  });

  it('a relink fails the calls in flight', async () => {
    const t = make();
    await ready(t);
    const call = t.call('x');
    t.relink({ url: 'ws://127.0.0.1:2', token: 'new' });
    await expect(Promise.race([call, Promise.resolve('hung')])).rejects.toBe('connection lost');
  });

  it('fails only unanswered opens on request, and stays closed once closed', async () => {
    const t = make();
    await ready(t);
    const first = t.openPty('a1', 80, 24, () => {});
    sock().text({ type: 'pty_opened', id: 1, generation: 7, native: true });
    await first;
    const second = expect(t.openPty('a2', 80, 24, () => {})).rejects.toBe('gone');
    t.failOpens('gone');
    await second;
    t.relink({ url: 'ws://127.0.0.1:2', token: 'new' });
    sock().open();
    sock().text(welcome);
    expect(sock().frames().filter((f) => f.type === 'pty_open').map((f) => f.agent_id)).toEqual(['a1']);
    t.close();
    const n = FakeSocket.all.length;
    t.relink({ url: 'ws://127.0.0.1:3', token: 'x' });
    expect(FakeSocket.all.length).toBe(n);
  });

  describe('simulators', () => {
    const opens = () => sock().frames().filter((f) => f.type === 'sim_open');

    it('pictures_reach_their_pane_and_terminals_are_unaffected', async () => {
      const t = make();
      await ready(t);
      const bytes: number[] = [];
      const pty = t.openPty('a1', 80, 24, (b) => bytes.push(...b));
      const one: SimMsg[] = [];
      const two: SimMsg[] = [];
      const h = t.openSim('U1', 900, (m) => one.push(m));
      t.openSim('U2', 700, (m) => two.push(m));
      const [a, b] = opens();
      expect(a).toEqual({ type: 'sim_open', id: a.id, udid: 'U1', max_height: 900 });
      const p = sock().frames().find((f) => f.type === 'pty_open').id;
      expect(new Set([a.id, b.id, p]).size).toBe(3);
      sock().text({ type: 'pty_opened', id: p, generation: 1, native: true });
      await pty;
      sock().bytes(a.id, 2, 0, 0, 0, 0, 0, 0, 0, 5, 9);
      sock().bytes(p, 1, 2);
      sock().bytes(b.id, 77);
      expect(one).toEqual([{ kind: 'frame', key: true, timeUs: 5, data: new Uint8Array([9]) }]);
      expect(two).toMatchObject([{ kind: 'error', code: 'bad_frame' }]);
      expect(bytes).toEqual([1, 2]);
      h.input({ t: 'home' });
      h.size(500);
      h.close();
      expect(sock().frames().slice(-3)).toEqual([
        { type: 'sim_input', id: a.id, event: { t: 'home' } },
        { type: 'sim_size', id: a.id, max_height: 500 },
        { type: 'sim_close', id: a.id },
      ]);
      sock().bytes(a.id, 77);
      expect(one.length).toBe(1);
    });

    it('opens_again_after_a_reconnect_under_a_new_id_and_says_so_until_then', async () => {
      const t = make();
      await ready(t);
      const got: SimMsg[] = [];
      const h = t.openSim('U1', 900, (m) => got.push(m));
      const closed = t.openSim('U2', 900, () => {});
      const first = opens()[0].id;
      h.size(600);
      closed.close();
      sock().drop();
      expect(got).toMatchObject([{ kind: 'error', code: 'reconnecting' }]);
      h.input({ t: 'home' }); // lost: never replayed
      vi.advanceTimersByTime(100);
      sock().open();
      sock().text(welcome);
      expect(opens()).toEqual([{ type: 'sim_open', id: expect.any(Number), udid: 'U1', max_height: 600 }]);
      expect(opens()[0].id).not.toBe(first);
      expect(sock().frames().some((f) => f.type === 'sim_input')).toBe(false);
      sock().bytes(first, 77);
      expect(got.length).toBe(1);
      sock().bytes(opens()[0].id, 77);
      expect(got.length).toBe(2);
    });

    it('opened_while_the_link_is_down_it_waits', async () => {
      const t = make();
      await ready(t);
      sock().drop();
      const got: SimMsg[] = [];
      t.openSim('U1', 900, (m) => got.push(m));
      await Promise.resolve();
      expect(got).toMatchObject([{ code: 'reconnecting' }]);
      vi.advanceTimersByTime(100);
      sock().open();
      sock().text(welcome);
      expect(opens().length).toBe(1);
    });
  });
});
