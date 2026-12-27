import { BehaviorSubject, Observable, Subject, Subscription } from 'rxjs';
import { ConnState, PtyHandle, Transport } from './transport';

/** Commands the app answers itself in client mode (checked by api_coverage.rs). */
export const APP_METHODS: ReadonlySet<string> = new Set([
  'app_flavor',
  'app_version',
  'clipboard_read_text',
  'clipboard_write_text',
  'install_update',
  'update_available',
  'updated_to_version',
  'open_url',
  'reveal_workspace',
  'edit_commands_file',
  'ticket_open_file',
  'ticket_open_mock',
  'qa_result',
  'server_connection',
  'show_banner',
  'preview_alert_sound',
  'voice_status',
  'voice_start',
  'voice_stop',
  'voice_cancel',
  'remotes_list',
  'remote_add',
  'remote_update',
  'remote_remove',
  'remote_connect',
  'remote_disconnect',
  'remote_status',
]);
/** Events only the app raises. */
export const APP_EVENTS: ReadonlySet<string> = new Set(['focus-agent', 'open-ticket', 'update-available', 'voice:event']);

/** Client mode: the runtime is a server on this machine, the rest is the app's. */
export class ServerTransport implements Transport {
  readonly state$: Observable<ConnState>;
  readonly resync$: Observable<void>;

  constructor(
    private readonly app: Transport,
    private readonly server: Transport,
  ) {
    this.state$ = server.state$;
    this.resync$ = server.resync$;
  }

  call<T>(method: string, args?: object): Promise<T> {
    return (APP_METHODS.has(method) ? this.app : this.server).call<T>(method, args);
  }

  on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    // The app's own link to the server already shows these.
    if (event === 'remote-banner') return Promise.resolve(() => {});
    return (APP_EVENTS.has(event) ? this.app : this.server).on<T>(event, cb);
  }

  openPty(agentId: string, cols: number, rows: number, onBytes: (b: Uint8Array) => void): Promise<PtyHandle> {
    return this.server.openPty(agentId, cols, rows, onBytes);
  }
}

export interface ServerAddress {
  port: number;
  token: string;
}

/** A link to the server, as `WsTransport` is. */
export interface ServerLink extends Transport {
  connect(): void;
  close(): void;
  /** Why the handshake was refused, if it was. */
  readonly failure: string | null;
}

const ASK_EVERY_MS = 2000;

interface Waiting {
  run: (t: Transport) => void;
  fail: (reason: string) => void;
}

interface Sub {
  event: string;
  cb: (data: unknown) => void;
  off?: () => void;
}

/** A terminal on the server, kept so a new link can ask for it again. */
interface Pty {
  agentId: string;
  cols: number;
  rows: number;
  onBytes: (b: Uint8Array) => void;
  inner?: PtyHandle;
  /** Both set while the first open is unanswered. */
  opened?: (h: PtyHandle) => void;
  failed?: (reason: unknown) => void;
}

/**
 * This machine's runtime, wherever it is: asks once, holds everything until the
 * answer, then uses the app (null) or the server. In client mode a refused
 * link (the server restarted with a new token) is asked for again, and the app's
 * own runtime is never used.
 */
export class LocalTransport implements Transport {
  private readonly state = new BehaviorSubject<ConnState>('reconnecting');
  private readonly resync = new Subject<void>();
  readonly state$: Observable<ConnState> = this.state.asObservable();
  readonly resync$: Observable<void> = this.resync.asObservable();

  private target: Transport | null = null;
  private client = false;
  private link: ServerLink | null = null;
  private linkSubs: Subscription[] = [];
  /** Why the last ask failed; null while asking or connected. */
  private down: string | null = null;
  private askedAt = 0;
  /** Events may have been missed: resync on the next connect. */
  private stale = false;
  private readonly waiting: Waiting[] = [];
  private readonly subs = new Set<Sub>();
  private readonly ptys = new Set<Pty>();

  constructor(
    private readonly app: Transport,
    private readonly ask: () => Promise<ServerAddress | null>,
    private readonly makeLink: (a: ServerAddress) => ServerLink,
  ) {
    this.connect();
  }

  call<T>(method: string, args?: object): Promise<T> {
    return this.send((t) => t.call<T>(method, args));
  }

  openPty(agentId: string, cols: number, rows: number, onBytes: (b: Uint8Array) => void): Promise<PtyHandle> {
    return this.send((t) => {
      if (!this.client) return t.openPty(agentId, cols, rows, onBytes);
      return new Promise<PtyHandle>((resolve, reject) => {
        const p: Pty = { agentId, cols, rows, onBytes, opened: resolve, failed: reject };
        this.ptys.add(p);
        this.open(p, t);
      });
    });
  }

  on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    const place = (t: Transport | null): Promise<() => void> => {
      if (!this.client || APP_EVENTS.has(event)) return this.app.on<T>(event, cb);
      const sub: Sub = { event, cb: cb as (data: unknown) => void };
      this.subs.add(sub);
      if (t) this.attach(sub, t);
      return Promise.resolve(() => {
        this.subs.delete(sub);
        sub.off?.();
      });
    };
    if (this.target || this.client) return place(this.target);
    return new Promise((resolve) => {
      this.waiting.push({ run: (t) => resolve(place(t)), fail: () => resolve(place(null)) });
    });
  }

  private send<T>(go: (t: Transport) => Promise<T>): Promise<T> {
    if (this.target) return go(this.target);
    if (this.down !== null) {
      if (Date.now() - this.askedAt < ASK_EVERY_MS) return Promise.reject(this.down);
      this.connect();
    }
    return new Promise<T>((resolve, reject) => {
      this.waiting.push({ run: (t) => void go(t).then(resolve, reject), fail: reject });
    });
  }

  private connect(): void {
    this.down = null;
    this.askedAt = Date.now();
    this.ask().then(
      (a) => {
        if (a) this.useServer(a);
        else if (this.client) this.fail('the server is not available');
        else this.useApp();
      },
      (e) => this.fail(String(e)),
    );
  }

  private useApp(): void {
    this.target = this.app;
    this.state.next('connected');
    this.flush((w) => w.run(this.app));
  }

  private useServer(a: ServerAddress): void {
    this.client = true;
    const link = this.makeLink(a);
    const target = new ServerTransport(this.app, link);
    this.link = link;
    this.target = target;
    for (const s of this.subs) this.attach(s, target);
    for (const p of this.ptys) this.open(p, target);
    this.flush((w) => w.run(target));
    this.linkSubs = [
      link.state$.subscribe((s) => {
        if (link.failure) return this.relink();
        this.state.next(s);
        if (s === 'connected' && this.stale) {
          this.stale = false;
          // After the link has sent its subscribe, so the refetch misses nothing.
          queueMicrotask(() => this.resync.next());
        }
      }),
      link.resync$.subscribe(() => this.resync.next()),
    ];
    link.connect();
  }

  /** The server refused the link: ask where it is now. */
  private relink(): void {
    for (const s of this.linkSubs.splice(0)) s.unsubscribe();
    this.link?.close();
    this.link = null;
    this.target = null;
    this.stale = true;
    for (const s of this.subs) s.off = undefined;
    for (const p of this.ptys) p.inner = undefined;
    this.state.next('reconnecting');
    setTimeout(() => this.connect(), Math.max(0, this.askedAt + ASK_EVERY_MS - Date.now()));
  }

  private fail(reason: string): void {
    this.client = true;
    this.down = reason;
    this.stale = true;
    this.state.next('offline');
    for (const p of this.ptys) {
      if (!p.failed) continue;
      this.ptys.delete(p);
      p.failed(reason);
    }
    this.flush((w) => w.fail(reason));
  }

  private flush(f: (w: Waiting) => void): void {
    for (const w of this.waiting.splice(0)) f(w);
  }

  private attach(sub: Sub, t: Transport): void {
    void t.on(sub.event, sub.cb).then((off) => {
      if (this.target !== t) return;
      if (this.subs.has(sub)) sub.off = off;
      else off();
    });
  }

  private open(p: Pty, t: Transport): void {
    const { cols, rows } = p;
    t.openPty(p.agentId, cols, rows, p.onBytes).then(
      (h) => {
        if (this.target !== t) return;
        p.inner = h;
        // Resized while the server was being asked.
        if (p.cols !== cols || p.rows !== rows) void h.resize(p.cols, p.rows);
        p.opened?.(this.handle(p, h));
        p.opened = p.failed = undefined;
      },
      (e) => {
        if (this.target !== t || !p.failed) return;
        this.ptys.delete(p);
        p.failed(e);
      },
    );
  }

  /** Stays the same across links; `gen` is the first one's. */
  private handle(p: Pty, first: PtyHandle): PtyHandle {
    return {
      gen: first.gen,
      native: first.native,
      write: async (data, binary) => p.inner?.write(data, binary),
      resize: async (cols, rows) => {
        p.cols = cols;
        p.rows = rows;
        await p.inner?.resize(cols, rows);
      },
      close: async () => {
        this.ptys.delete(p);
        await p.inner?.close();
      },
    };
  }
}
