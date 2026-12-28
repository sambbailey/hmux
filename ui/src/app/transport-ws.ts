import { BehaviorSubject, Observable, Subject } from 'rxjs';
import { ConnState, PtyHandle, Transport } from './transport';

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
}

/** A refused handshake: retrying cannot help, so the link stays offline. */
const FATAL_CODES = new Set(['protocol_mismatch', 'unauthorized', 'hello_required']);

const PROTOCOL = 1;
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
  private nextPty = 1;
  private readonly calls = new Map<number, Pending>();
  /** Calls made before the link is up; sent on the next welcome. */
  private readonly waiting: { frame: object; p: Pending; timer: ReturnType<typeof setTimeout> }[] = [];
  /** Whether a first connection attempt has already ended without a welcome. */
  private triedOnce = false;
  private readonly listeners = new Map<string, Set<(d: unknown) => void>>();
  private readonly ptys = new Map<number, Pty>();
  private subscribed = false;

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
    this.o = { ...this.o, ...to };
    this.fatal = null;
    this.ready = false;
    this.triedOnce = false;
    this.attempt = 0;
    this.state.next('reconnecting');
    this.connect();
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
    const id = this.nextPty++;
    const pty: Pty = { agentId, cols, rows, native: true, onBytes, wanted };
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
          write: async (data, binary) => this.sendIfReady(binary ? { type: 'pty_input', id, data, binary } : { type: 'pty_input', id, data }),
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

  private sendPtyOpen(id: number, p: Pty): void {
    if (p.wanted && !p.wanted()) {
      p.failed?.('closed');
      this.ptys.delete(id);
      return;
    }
    p.asked = true;
    this.sendRaw({ type: 'pty_open', id, agent_id: p.agentId, cols: p.cols, rows: p.rows, native: p.native });
  }

  private sendRaw(frame: object): void {
    if (this.ws && this.ws.readyState === OPEN) this.ws.send(JSON.stringify(frame));
  }

  private sendIfReady(frame: object): void {
    if (this.ready) this.sendRaw(frame);
  }

  private onText(f: Record<string, unknown>): void {
    switch (f['type']) {
      case 'welcome':
        this.ready = true;
        this.attempt = 0;
        this.state.next('connected');
        if (this.subscribed) this.sendRaw({ type: 'subscribe' });
        for (const [id, p] of this.ptys) this.sendPtyOpen(id, p);
        for (const w of this.waiting.splice(0)) {
          clearTimeout(w.timer);
          const id = (w.frame as { id: number }).id;
          this.calls.set(id, w.p);
          this.sendRaw(w.frame);
        }
        if (this.everReady) this.resync.next();
        this.everReady = true;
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
                for (const cb of this.listeners.get('pane-exited') ?? []) cb({ agentId: p.agentId, message });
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
        for (const cb of this.listeners.get(f['event'] as string) ?? []) cb(f['data']);
        break;
      case 'pty_opened': {
        const p = this.ptys.get(f['id'] as number);
        if (!p) break;
        p.asked = false;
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
    this.ptys.get(id)?.onBytes(b.subarray(4));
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
