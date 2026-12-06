import { Observable, Subject } from 'rxjs';
import { ConnState, PtyHandle, Transport } from './transport';

export const LOCAL = 'local';

interface StateLike {
  workspaces: { id: string; connectionId?: string; agents?: { id: string }[] }[];
  selectedWorkspaceId?: string | null;
}

interface Listener {
  event: string;
  cb: (d: unknown) => void;
  offs: Map<string, () => void>;
  dead: boolean;
}

/**
 * One `Transport` over this app's own runtime plus any number of remotes.
 * Commands go to the connection that owns the workspace or agent they name;
 * `get_state` is the union. A remote that is down drops out of the union and
 * fails only its own commands.
 */
export class RoutingTransport implements Transport {
  private readonly remotes = new Map<string, Transport>();
  /** Workspace and agent ids owned by a remote (anything else is local). */
  private readonly owner = new Map<string, string>();
  private readonly listeners = new Set<Listener>();
  private readonly resync = new Subject<void>();
  private resyncSubs = new Map<string, { unsubscribe(): void }>();
  private selected: string | null = null;

  constructor(private readonly local: Transport) {
    this.local.resync$.subscribe(() => this.resync.next());
  }

  readonly resync$: Observable<void> = this.resync.asObservable();
  get state$(): Observable<ConnState> {
    return this.local.state$;
  }

  /** State of one connection (`local` or a remote id). */
  connectionState$(id: string): Observable<ConnState> | undefined {
    return id === LOCAL ? this.local.state$ : this.remotes.get(id)?.state$;
  }

  /** Tell the app to refetch (a remote just came up or went away). */
  notifyResync(): void {
    this.resync.next();
  }

  addRemote(id: string, t: Transport): void {
    this.remotes.set(id, t);
    this.resyncSubs.set(
      id,
      t.resync$.subscribe(() => this.resync.next()),
    );
    for (const l of this.listeners) this.subscribe(l, id, t);
  }

  removeRemote(id: string): void {
    this.remotes.delete(id);
    this.resyncSubs.get(id)?.unsubscribe();
    this.resyncSubs.delete(id);
    for (const [k, v] of this.owner) if (v === id) this.owner.delete(k);
    for (const l of this.listeners) {
      l.offs.get(id)?.();
      l.offs.delete(id);
    }
  }

  connectionOf(id: string | undefined): string {
    return (id && this.owner.get(id)) || LOCAL;
  }

  private transport(connection: string): Transport {
    if (connection === LOCAL) return this.local;
    const t = this.remotes.get(connection);
    if (!t) throw 'unknown connection';
    return t;
  }

  async call<T>(method: string, args?: object): Promise<T> {
    if (method === 'get_state') return (await this.mergedState()) as T;
    const a = (args ?? {}) as Record<string, unknown>;
    let connection: string;
    let sent = args;
    if (typeof a['connectionId'] === 'string') {
      connection = a['connectionId'];
      const { connectionId: _drop, ...rest } = a;
      sent = rest;
    } else {
      connection = this.connectionOf((a['workspaceId'] ?? a['agentId']) as string | undefined);
    }
    const result = await this.transport(connection).call<T>(method, sent);
    this.learn(method, connection, a, result);
    return result;
  }

  private learn(method: string, connection: string, args: Record<string, unknown>, result: unknown): void {
    const r = result as { id?: string; agents?: { id: string }[] } | undefined;
    if (method === 'select_workspace') {
      this.selected = connection === LOCAL ? null : (args['workspaceId'] as string);
    }
    if (connection === LOCAL) return;
    if ((method === 'create_workspace' || method === 'create_agent') && r?.id) {
      this.owner.set(r.id, connection);
      for (const a of r.agents ?? []) this.owner.set(a.id, connection);
    }
  }

  private async mergedState(): Promise<StateLike> {
    const ids = [...this.remotes.keys()];
    const [local, ...rest] = await Promise.allSettled([
      this.local.call<StateLike>('get_state'),
      ...ids.map((id) => this.remotes.get(id)!.call<StateLike>('get_state')),
    ]);
    if (local.status === 'rejected') throw local.reason;
    const workspaces = [...local.value.workspaces];
    ids.forEach((id, i) => {
      const r = rest[i];
      if (r.status !== 'fulfilled') return; // down: its workspaces drop out
      for (const w of r.value.workspaces) {
        this.owner.set(w.id, id);
        for (const a of w.agents ?? []) this.owner.set(a.id, id);
        workspaces.push({ ...w, connectionId: id });
      }
    });
    const selected =
      this.selected && workspaces.some((w) => w.id === this.selected)
        ? this.selected
        : local.value.selectedWorkspaceId;
    return { ...local.value, workspaces, selectedWorkspaceId: selected };
  }

  async on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    const l: Listener = { event, cb: cb as (d: unknown) => void, offs: new Map(), dead: false };
    this.listeners.add(l);
    await Promise.all([
      this.subscribe(l, LOCAL, this.local),
      ...[...this.remotes].map(([id, t]) => this.subscribe(l, id, t)),
    ]);
    return () => {
      l.dead = true;
      this.listeners.delete(l);
      for (const off of l.offs.values()) off();
      l.offs.clear();
    };
  }

  private async subscribe(l: Listener, id: string, t: Transport): Promise<void> {
    const off = await t.on(l.event, l.cb);
    if (l.dead || (id !== LOCAL && !this.remotes.has(id))) off();
    else l.offs.set(id, off);
  }

  openPty(
    agentId: string,
    cols: number,
    rows: number,
    onBytes: (b: Uint8Array) => void,
  ): Promise<PtyHandle> {
    return this.transport(this.connectionOf(agentId)).openPty(agentId, cols, rows, onBytes);
  }
}

