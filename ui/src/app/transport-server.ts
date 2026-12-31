import { BehaviorSubject, Observable, skip, Subject } from 'rxjs';
import { SimMsg } from './sim/sim-wire';
import { ConnState, PtyHandle, SimHandle, Transport } from './transport';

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
  'open_mock_html',
  'qa_result',
  'server_connection',
  'server_retry',
  'open_login_items',
  'show_server_log',
  'quit_app',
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
  'app_install_id',
  'remote_claude_start',
  'remote_claude_stop',
  'ssh_config_hosts',
]);
/** Events only the app raises. */
export const APP_EVENTS: ReadonlySet<string> = new Set(['focus-agent', 'open-ticket', 'update-available', 'voice:event', 'remote-claude-ended']);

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

  openPty(agentId: string, cols: number, rows: number, onBytes: (b: Uint8Array) => void, wanted?: () => boolean): Promise<PtyHandle> {
    return this.server.openPty(agentId, cols, rows, onBytes, wanted);
  }

  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    return this.server.openSim(udid, maxHeight, onMsg);
  }
}

export interface ServerAddress {
  port: number;
  token: string;
}

export function serverUrl(port: number): string {
  return `ws://127.0.0.1:${port}`;
}

/** Why the server did not start, as `server_connection` rejects (start_error.rs). */
export interface StartError {
  code: 'none' | 'off' | 'port' | 'newer' | 'older';
  message: string;
  /** The app's version, and the running server's. */
  app: string;
  server: string | null;
  port: number;
  /** Who has the port. */
  program: string | null;
  log: string[];
}

/** A rejection that says no code (a plain string) is `none`. */
function startError(e: unknown): StartError {
  if (typeof e === 'object' && e !== null && 'code' in e) return e as StartError;
  return { code: 'none', message: String(e), app: '', server: null, port: 0, program: null, log: [] };
}

/** A link to the server, as `WsTransport` is. */
export interface ServerLink extends Transport {
  connect(): void;
  relink(to: { url: string; token: string }): void;
  /** Why the handshake was refused, if it was. */
  readonly failure: string | null;
  /** Throw away what was held for the server, and hold no more until it is back. */
  dropHeld(): void;
}

const ASK_EVERY_MS = 2000;

interface Waiting {
  run: (t: Transport) => void;
  /** Absent for a terminal: it waits for the recovery instead. */
  fail?: (reason: string) => void;
}

/** A subscription made while there is no link to hold it. */
interface Sub {
  event: string;
  cb: (data: unknown) => void;
  off?: () => void;
  dead?: boolean;
}

/**
 * This machine's runtime, wherever it is: asks once, holds everything until the
 * answer, then uses the app (null) or the server. A failed ask is repeated
 * until one is answered; the app's own commands work meanwhile, and terminals
 * wait. In client mode a refused
 * link (the server restarted with a new token) is asked for again, and the app's
 * own runtime is never used.
 */
export class LocalTransport implements Transport {
  private readonly state = new BehaviorSubject<ConnState>('reconnecting');
  private readonly resync = new Subject<void>();
  readonly state$: Observable<ConnState> = this.state.asObservable();
  readonly resync$: Observable<void> = this.resync.asObservable();
  private readonly error = new BehaviorSubject<StartError | null>(null);
  /** Why the server is not there; null again once connected. */
  readonly startError$: Observable<StartError | null> = this.error.asObservable();
  /** An ask is unanswered. */
  private asking = false;

  /** Where calls go; null while asking. */
  private target: Transport | null = null;
  private client = false;
  /** Made once, then relinked: it keeps the subscriptions and terminals. */
  private link: ServerLink | null = null;
  private server: ServerTransport | null = null;
  /** Why the last ask failed; null while asking or connected. */
  private down: string | null = null;
  /** The next ask, when one is due. There is never more than one. */
  private next: ReturnType<typeof setTimeout> | null = null;
  private askedAt = 0;
  /** Whether the link was ever up: from then on it resyncs by itself. */
  private up = false;
  /** Events may have been missed before the link was first up. */
  private stale = false;
  private readonly waiting: Waiting[] = [];
  private readonly held = new Set<Sub>();

  constructor(
    private readonly app: Transport,
    private readonly ask: () => Promise<ServerAddress | null>,
    private readonly makeLink: (a: ServerAddress) => ServerLink,
  ) {
    this.connect();
  }

  call<T>(method: string, args?: object): Promise<T> {
    if (APP_METHODS.has(method)) return this.app.call<T>(method, args);
    // The link holds a prompt until it is back, also while its address is asked for.
    if (method === 'acp_prompt' && this.server) return this.server.call<T>(method, args);
    return this.send((t) => t.call<T>(method, args));
  }

  openPty(agentId: string, cols: number, rows: number, onBytes: (b: Uint8Array) => void, wanted?: () => boolean): Promise<PtyHandle> {
    const go = (t: Transport) => t.openPty(agentId, cols, rows, onBytes, wanted);
    if (this.target) return go(this.target);
    return new Promise<PtyHandle>((resolve, reject) => {
      this.waiting.push({
        run: (t) => {
          if (wanted && !wanted()) reject('closed');
          else void go(t).then(resolve, reject);
        },
      });
    });
  }

  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    if (this.target) return this.target.openSim(udid, maxHeight, onMsg);
    let there: SimHandle | null = null;
    let gone = false;
    this.waiting.push({ run: (t) => void (gone || (there = t.openSim(udid, maxHeight, onMsg))) });
    return {
      input: (e) => there?.input(e),
      size: (h) => {
        maxHeight = h;
        there?.size(h);
      },
      close: () => {
        gone = true;
        there?.close();
      },
    };
  }

  on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    const place = (): Promise<() => void> => {
      if (!this.client || APP_EVENTS.has(event)) return this.app.on<T>(event, cb);
      if (this.server) return this.server.on<T>(event, cb);
      const sub: Sub = { event, cb: cb as (data: unknown) => void };
      this.held.add(sub);
      return Promise.resolve(() => {
        sub.dead = true;
        this.held.delete(sub);
        sub.off?.();
      });
    };
    if (this.target || this.client) return place();
    return new Promise((resolve) => {
      this.waiting.push({ run: () => resolve(place()), fail: () => resolve(place()) });
    });
  }

  /** A client of a server whose link is down. */
  get away(): boolean {
    return this.client && this.state.value !== 'connected';
  }

  /** "Try again": have the app install the server anew, then ask at once. */
  retry(): void {
    void this.app
      .call('server_retry')
      .catch(() => {})
      .then(() => {
        // The link may have come back by itself meanwhile.
        if (this.asking || this.linked) return;
        this.cancelNext();
        this.connect();
      });
  }

  /** The error card is up: hold nothing more, and ask why a lost link is down. */
  giveUp(): void {
    this.link?.dropHeld();
    if (this.link && !this.linked && !this.asking && this.next === null && this.error.value === null) this.connect();
  }

  /** The link to the server is up. */
  private get linked(): boolean {
    return this.link !== null && this.state.value === 'connected';
  }

  private cancelNext(): void {
    if (this.next !== null) clearTimeout(this.next);
    this.next = null;
  }

  private send<T>(go: (t: Transport) => Promise<T>): Promise<T> {
    if (this.target) return go(this.target);
    if (this.down !== null) return Promise.reject(this.down);
    return new Promise<T>((resolve, reject) => {
      this.waiting.push({ run: (t) => void go(t).then(resolve, reject), fail: reject });
    });
  }

  private connect(): void {
    this.down = null;
    this.askedAt = Date.now();
    this.asking = true;
    this.ask().then(
      (a) => {
        this.asking = false;
        // It came back by itself: the answer is late, and the link is fine.
        if (this.linked) return;
        if (a) this.useServer(a);
        else if (this.server) this.fail(startError('the server is not available'));
        else this.useApp();
      },
      (e) => {
        this.asking = false;
        if (!this.linked) this.fail(startError(e));
      },
    );
  }

  private useApp(): void {
    // After a failed ask we took this for client mode, and events were missed.
    const missed = this.client;
    this.client = false;
    this.target = this.app;
    this.state.next('connected');
    this.error.next(null);
    const moved = this.moveHeld(this.app);
    this.flush((w) => w.run(this.app));
    if (missed) void moved.then(() => this.resync.next());
  }

  /** Subscribe on `t` what was held while there was nowhere to. */
  private moveHeld(t: Transport): Promise<unknown> {
    const moved = [...this.held].map((sub) =>
      t.on(sub.event, sub.cb).then((off) => (sub.dead ? off() : (sub.off = off))),
    );
    this.held.clear();
    return Promise.all(moved);
  }

  private useServer(a: ServerAddress): void {
    this.client = true;
    if (this.link && this.server) {
      this.link.relink({ url: serverUrl(a.port), token: a.token });
      this.use(this.server);
      return;
    }
    const link = this.makeLink(a);
    const server = new ServerTransport(this.app, link);
    this.link = link;
    this.server = server;
    void this.moveHeld(server);
    this.use(server);
    // skip: the first value is where the link starts, not a drop.
    link.state$.pipe(skip(1)).subscribe((s) => {
      if (link.failure) return this.refused();
      this.state.next(s);
      if (s === 'reconnecting') this.stale = true;
      if (s !== 'connected') return;
      this.cancelNext();
      this.down = null;
      this.error.next(null);
      // After the link has sent its subscribe, so the refetch misses nothing.
      if (this.stale && !this.up) queueMicrotask(() => this.resync.next());
      this.stale = false;
      this.up = true;
    });
    link.resync$.subscribe(() => this.resync.next());
    link.connect();
  }

  private use(server: ServerTransport): void {
    this.target = server;
    this.flush((w) => w.run(server));
  }

  /** The server refused the link: ask where it is now. */
  private refused(): void {
    this.target = null;
    this.stale = true;
    this.state.next('reconnecting');
    this.askIn(Math.max(0, this.askedAt + ASK_EVERY_MS - Date.now()));
  }

  private askIn(ms: number): void {
    this.next ??= setTimeout(() => {
      this.next = null;
      this.connect();
    }, ms);
  }

  private fail(error: StartError): void {
    const reason = error.message;
    this.client = true;
    this.down = reason;
    this.stale = true;
    this.state.next('offline');
    this.error.next(error);
    const all = this.waiting.splice(0);
    this.waiting.push(...all.filter((w) => !w.fail));
    for (const w of all) w.fail?.(reason);
    this.askIn(ASK_EVERY_MS);
  }

  private flush(f: (w: Waiting) => void): void {
    for (const w of this.waiting.splice(0)) f(w);
  }
}
