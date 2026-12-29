import { BehaviorSubject, Observable, Subject } from 'rxjs';
import { SimMsg, parseSim } from './sim/sim-wire';
import { ConnState, PtyHandle, SimHandle, Transport } from './transport';

/** The slice of `WebSocket` the transport uses (so tests can fake it). */
export interface WebSocketLike {
  binaryType: string;
  readyState: number;
  onopen: (() => void) | null;
  onmessage: ((e: { data: string | ArrayBuffer }) => void) | null;
  onclose: (() => void) | null;
  send(data: string): void;
  close(): void;
}

export interface WsOptions {
  url: string;
  token: string;
  client?: string;
  /** Bumped with the daemon on any change an old app could misread. */
  protocol?: number;
  socketFactory?: (url: string) => WebSocketLike;
  /** Wait before reconnect attempt `n` (0-based). */
  backoffMs?: (attempt: number) => number;
  /** How long a call may wait for the first connection before it fails. */
  firstConnectMs?: number;
  /**
   * Keep what is typed while the link is down (terminal input and chat prompts)
   * and send it when it is back. Only for this Mac's server.
   */
  holdInput?: boolean;
}

interface Pending {
  resolve: (v: unknown) => void;
  reject: (e: string) => void;
}

interface Pty {
  agentId: string;
  cols: number;
  rows: number;
  /** Ask for a native stream (see `Attached`). */
  native: boolean;
  onBytes: (b: Uint8Array) => void;
  opened?: (gen: number, native: boolean) => void;
  wanted?: () => boolean;
  /** Set while the first open is unanswered. */
  failed?: (message: string) => void;
  /** A `pty_open` is unanswered. */
  asked?: boolean;
  /** The agent's session it was opened on last: another once it was started anew. */
  session?: string;
  /** Opened on this connection: input goes straight out. */
  live?: boolean;
  /** Input typed while it was not, oldest first. */
  held: { data: string; binary?: boolean }[];
  heldBytes: number;
  /** Something did not fit: nothing after it is held either. */
  full?: boolean;
}

interface Sim {
  udid: string;
  maxHeight: number;
  onMsg: (m: SimMsg) => void;
}

const RECONNECTING: SimMsg = { kind: 'error', code: 'reconnecting', message: 'Not connected to the hmux server' };

/** A refused handshake: retrying cannot help, so the link stays offline. */
const FATAL_CODES = new Set(['protocol_mismatch', 'unauthorized', 'hello_required']);

const PROTOCOL = 1;
const HELD_BYTES = 64 * 1024;
const OPEN = 1;

export function defaultBackoff(attempt: number): number {
  return Math.min(500 * 2 ** attempt, 15_000);
}

/** Commands and events against a daemon over one WebSocket, with reconnect. */
export class WsTransport implements Transport {
  private readonly state = new BehaviorSubject<ConnState>('reconnecting');
  private readonly resync = new Subject<void>();
  readonly state$: Observable<ConnState> = this.state.asObservable();
  readonly resync$: Observable<void> = this.resync.asObservable();

  private ws: WebSocketLike | null = null;
  private ready = false;
  private everReady = false;
  private fatal: string | null = null;
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private nextId = 1;
  /** Terminals and simulators: their binary frames are told apart by it. */
  private nextStream = 1;
  private readonly calls = new Map<number, Pending>();
  /** Calls made before the link is up; sent on the next welcome. */
  private readonly waiting: { frame: object; p: Pending; timer: ReturnType<typeof setTimeout> }[] = [];
  /** Whether a first connection attempt has already ended without a welcome. */
  private triedOnce = false;
  private readonly listeners = new Map<string, Set<(d: unknown) => void>>();
  private readonly ptys = new Map<number, Pty>();
  /** By stream ID, a new one for each connection. */
  private sims = new Map<number, Sim>();
  private subscribed = false;
  /** Prompts made while the link was down; sent after the resync. */
  private readonly prompts: { method: string; args: object; p: Pending }[] = [];
  /** The link was given up on: nothing is held until it is back. */
  private givenUp = false;

  constructor(private o: WsOptions) {}

  /** Why the link is permanently offline (refused handshake), if it is. */
  get failure(): string | null {
    return this.fatal === 'closed' ? null : this.fatal;
  }

  connect(): void {
    if (this.ws || this.fatal) return;
    const make = this.o.socketFactory ?? ((u: string) => new WebSocket(u) as WebSocketLike);
    const ws = make(this.o.url);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    ws.onopen = () => {
      if (this.ws !== ws) return;
      this.sendRaw({
        type: 'hello',
        protocol: this.o.protocol ?? PROTOCOL,
        token: this.o.token,
        client: this.o.client ?? 'hmux-app',
      });
    };
    ws.onmessage = (e) => {
      if (this.ws !== ws) return; // a dead socket's late frames
      if (typeof e.data === 'string') this.onText(JSON.parse(e.data));
      else this.onBinary(new Uint8Array(e.data));
    };
    ws.onclose = () => {
      if (this.ws !== ws) return;
      this.ws = null;
      this.ready = false;
      this.triedOnce = true;
      this.notLive();
      this.failCalls('connection lost');
      this.failWaiting('not connected');
      if (this.fatal) return;
      this.state.next('reconnecting');
      const wait = (this.o.backoffMs ?? defaultBackoff)(this.attempt++);
      this.timer = setTimeout(() => {
        this.timer = null;
        this.connect();
      }, wait);
    };
  }

  /** Stop for good (a removed remote). */
  close(): void {
    if (this.timer) clearTimeout(this.timer);
    this.fatal = 'closed';
    const ws = this.ws;
    this.ws = null;
    ws?.close();
    this.failCalls('closed');
    this.failWaiting('closed');
    this.failPrompts('closed');
    this.state.next('offline');
  }

  /**
   * Start over at a new address after a refused handshake (a restarted local
   * server). Subscriptions and terminals are kept. Not used for remotes.
   */
  relink(to: { url: string; token: string }): void {
    if (this.fatal === 'closed') return;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const ws = this.ws;
    this.ws = null;
    ws?.close();
    // Its `onclose` is ignored now, so it would never fail them.
    this.failCalls('connection lost');
    this.o = { ...this.o, ...to };
    this.fatal = null;
    this.ready = false;
    this.notLive();
    this.triedOnce = false;
    this.attempt = 0;
    this.state.next('reconnecting');
    this.connect();
  }

  dropHeld(): void {
    this.givenUp = true;
    this.failPrompts('not connected');
    for (const p of this.ptys.values()) this.drop(p);
  }

  /** Reject the terminals still waiting for their first open, and forget them. */
  failOpens(reason: string): void {
    for (const [id, p] of this.ptys) {
      if (!p.failed) continue;
      p.failed(reason);
      this.ptys.delete(id);
    }
  }

  call<T>(method: string, args: object = {}): Promise<T> {
    // A call already sent is never sent again; only one not yet sent waits.
    if (method === 'acp_prompt' && this.o.holdInput && !this.ready && !this.givenUp && this.fatal !== 'closed') {
      return new Promise<T>((resolve, reject) => {
        this.prompts.push({ method, args, p: { resolve: resolve as (v: unknown) => void, reject } });
      });
    }
    if (this.fatal) return Promise.reject(this.fatal);
    return new Promise<T>((resolve, reject) => {
      const id = this.nextId++;
      const p: Pending = { resolve: resolve as (v: unknown) => void, reject };
      const frame = { type: 'call', id, method, args };
      if (this.ready) {
        this.calls.set(id, p);
        this.sendRaw(frame);
      } else if (this.triedOnce) {
        // The link was up or failed to come up: do not queue a call (a
        // mutation) to be sent later, when the user no longer expects it.
        reject('not connected');
      } else {
        const timer = setTimeout(() => {
          const i = this.waiting.findIndex((w) => w.p === p);
          if (i >= 0) this.waiting.splice(i, 1);
          reject('connection timed out');
        }, this.o.firstConnectMs ?? 10_000);
        this.waiting.push({ frame, p, timer });
      }
    });
  }

  async on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    let set = this.listeners.get(event);
    if (!set) this.listeners.set(event, (set = new Set()));
    set.add(cb as (d: unknown) => void);
    if (!this.subscribed) {
      this.subscribed = true;
      if (this.ready) this.sendRaw({ type: 'subscribe' });
    }
    return () => set.delete(cb as (d: unknown) => void);
  }

  openPty(
    agentId: string,
    cols: number,
    rows: number,
    onBytes: (b: Uint8Array) => void,
    wanted?: () => boolean,
  ): Promise<PtyHandle> {
    const id = this.nextStream++;
    const pty: Pty = { agentId, cols, rows, native: true, onBytes, wanted, held: [], heldBytes: 0 };
    this.ptys.set(id, pty);
    return new Promise<PtyHandle>((resolve, reject) => {
      pty.failed = (m) => reject(m);
      pty.opened = (gen, native) => {
        // Asked for again after a reconnect: the terminal is set up for this kind.
        pty.native = native;
        pty.opened = undefined;
        pty.failed = undefined;
        resolve({
          gen,
          native,
          write: async (data, binary) => {
            if (this.o.holdInput && !pty.live && !this.givenUp) return this.hold(pty, data, binary);
            // Input that can't be sent must not look delivered.
            if (!this.ready || this.ws?.readyState !== OPEN) throw new Error('not connected');
            this.sendRaw(this.inputFrame(id, data, binary));
          },
          resize: async (c, r) => {
            pty.cols = c;
            pty.rows = r;
            this.sendIfReady({ type: 'pty_resize', id, cols: c, rows: r });
          },
          close: async () => {
            this.ptys.delete(id);
            this.sendIfReady({ type: 'pty_close', id });
          },
        });
      };
      if (this.ready) this.sendPtyOpen(id, pty);
    });
  }

  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    const sim: Sim = { udid, maxHeight, onMsg };
    const id = () => [...this.sims].find(([, s]) => s === sim)?.[0];
    const first = this.nextStream++;
    this.sims.set(first, sim);
    if (this.ready) this.sendSimOpen(first, sim);
    else queueMicrotask(() => !this.ready && id() !== undefined && onMsg(RECONNECTING));
    const send = (frame: object) => id() !== undefined && this.sendIfReady({ ...frame, id: id() });
    return {
      input: (event) => void send({ type: 'sim_input', event }),
      size: (h) => {
        sim.maxHeight = h;
        send({ type: 'sim_size', max_height: h });
      },
      close: () => {
        send({ type: 'sim_close' });
        this.sims.delete(id() ?? -1);
      },
    };
  }

  private sendSimOpen(id: number, s: Sim): void {
    this.sendRaw({ type: 'sim_open', id, udid: s.udid, max_height: s.maxHeight });
  }

  /** On a new connection, under new IDs: nothing left over from the last one is theirs. */
  private reopenSims(): void {
    this.sims = new Map([...this.sims.values()].map((s) => [this.nextStream++, s]));
    for (const [id, s] of this.sims) this.sendSimOpen(id, s);
  }

  private sendPtyOpen(id: number, p: Pty): void {
    if (p.wanted && !p.wanted()) {
      p.failed?.('closed');
      this.ptys.delete(id);
      return;
    }
    p.asked = true;
    this.sendRaw({ type: 'pty_open', id, agent_id: p.agentId, cols: p.cols, rows: p.rows, native: p.native });
  }

  private inputFrame(id: number, data: string, binary?: boolean): object {
    return binary ? { type: 'pty_input', id, data, binary } : { type: 'pty_input', id, data };
  }

  private hold(p: Pty, data: string, binary?: boolean): void {
    // Raw input is one byte a character.
    const bytes = binary ? data.length : new TextEncoder().encode(data).length;
    if (p.full || p.heldBytes + bytes > HELD_BYTES) {
      p.full = true;
      return;
    }
    p.held.push({ data, binary });
    p.heldBytes += bytes;
  }

  private drop(p: Pty): void {
    p.held = [];
    p.heldBytes = 0;
    p.full = false;
  }

  private notLive(): void {
    for (const p of this.ptys.values()) p.live = false;
    for (const s of this.sims.values()) s.onMsg(RECONNECTING);
  }

  private failPrompts(why: string): void {
    for (const w of this.prompts.splice(0)) w.p.reject(why);
  }

  /** Whether this app's window is in front. Lost while the link is down: said again once it is up. */
  setActive(active: boolean): void {
    if (this.ready) this.sendRaw({ type: 'app_active', active });
  }

  private sendRaw(frame: object): void {
    if (this.ws && this.ws.readyState === OPEN) this.ws.send(JSON.stringify(frame));
  }

  private sendIfReady(frame: object): void {
    if (this.ready) this.sendRaw(frame);
  }

  /** A listener that throws does not keep the event from the others. */
  private tell(event: string, data: unknown): void {
    for (const cb of this.listeners.get(event) ?? []) {
      try {
        cb(data);
      } catch (e) {
        console.error(`hmux: a ${JSON.stringify(event)} listener failed`, e);
      }
    }
  }

  private onText(f: Record<string, unknown>): void {
    switch (f['type']) {
      case 'welcome':
        this.ready = true;
        this.givenUp = false;
        this.attempt = 0;
        this.state.next('connected');
        if (this.subscribed) this.sendRaw({ type: 'subscribe' });
        for (const [id, p] of this.ptys) this.sendPtyOpen(id, p);
        this.reopenSims();
        for (const w of this.waiting.splice(0)) {
          clearTimeout(w.timer);
          const id = (w.frame as { id: number }).id;
          this.calls.set(id, w.p);
          this.sendRaw(w.frame);
        }
        if (this.everReady) this.resync.next();
        this.everReady = true;
        for (const w of this.prompts.splice(0)) void this.call(w.method, w.args).then(w.p.resolve, w.p.reject);
        break;
      case 'result': {
        const p = this.calls.get(f['id'] as number);
        this.calls.delete(f['id'] as number);
        p?.resolve(f['ok']);
        break;
      }
      case 'error': {
        const message = String(f['message']);
        if (f['id'] == null) {
          const code = String(f['code']);
          if (FATAL_CODES.has(code)) {
            // A refused handshake (wrong token, protocol mismatch): say why and stay offline.
            this.fatal = message;
            this.failCalls(message);
            this.failWaiting(message);
            this.state.next('offline');
          } else if (code === 'pty_failed') {
            // The attach could not start: that terminal fails, the link is fine.
            const stream = f['stream'] as number | undefined;
            if (stream == null) {
              // An older daemon does not say which one.
              this.failOpens(message);
              break;
            }
            // Refused: not asked for again. An open one whose input failed stays.
            const p = this.ptys.get(stream);
            if (p?.asked) {
              if (p.failed) p.failed(message);
              else {
                // Already open: its pane hears it as it hears an ended terminal.
                this.tell('pane-exited', { agentId: p.agentId, message });
              }
              this.ptys.delete(stream);
            }
          }
          // too_slow, invalid_frame, ...: the server closes if it must, and the
          // normal reconnect path takes it from there.
          break;
        }
        const p = this.calls.get(f['id'] as number);
        this.calls.delete(f['id'] as number);
        p?.reject(message);
        break;
      }
      case 'event':
        // Its terminal ended or was started anew: what was typed was not meant for what runs now.
        if (f['event'] === 'pane-restarted' || f['event'] === 'pane-exited') {
          const agent = (f['data'] as { agentId?: string } | null)?.agentId;
          for (const p of this.ptys.values()) if (p.agentId === agent) this.drop(p);
        }
        this.tell(f['event'] as string, f['data']);
        break;
      case 'pty_opened': {
        const p = this.ptys.get(f['id'] as number);
        if (!p) break;
        p.asked = false;
        p.live = true;
        const session = typeof f['session'] === 'string' ? f['session'] : undefined;
        // Only for the session it was typed at; an older server does not say which.
        if (!session || session !== p.session) this.drop(p);
        p.session = session;
        for (const i of p.held) this.sendRaw(this.inputFrame(f['id'] as number, i.data, i.binary));
        this.drop(p);
        p.opened?.(f['generation'] as number, f['native'] === true);
        break;
      }
      case 'pty_closed':
        this.ptys.delete(f['id'] as number);
        break;
    }
  }

  private onBinary(b: Uint8Array): void {
    if (b.length < 4) return;
    const id = new DataView(b.buffer, b.byteOffset, 4).getUint32(0);
    const sim = this.sims.get(id);
    if (sim) sim.onMsg(parseSim(b.subarray(4)));
    else this.ptys.get(id)?.onBytes(b.subarray(4));
  }

  private failCalls(why: string): void {
    for (const p of this.calls.values()) p.reject(why);
    this.calls.clear();
  }

  private failWaiting(why: string): void {
    for (const w of this.waiting.splice(0)) {
      clearTimeout(w.timer);
      w.p.reject(why);
    }
  }
}
