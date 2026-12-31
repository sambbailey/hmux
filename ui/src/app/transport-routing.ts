import { Observable, Subject } from 'rxjs';
import type { LayoutNode, RunOn } from './api.service';
import { leaves } from './group-layout';
import { SimMsg } from './sim/sim-wire';
import { ConnState, PtyHandle, SimHandle, Transport } from './transport';

export const LOCAL = 'local';

interface AgentLike {
  id: string;
  runOn?: unknown;
}
interface GroupLike {
  id: string;
  tree: LayoutNode;
}
interface StateLike {
  workspaces: { id: string; connectionId?: string; agents?: AgentLike[]; groups?: GroupLike[] }[];
  selectedWorkspaceId?: string | null;
  heats?: unknown[];
}

/** Events about this machine (its agents' accounts, its settings, its installed agents, its mic, its simulators, its saved servers, the Claude it runs for remotes): a remote's are not ours. */
const LOCAL_ONLY_EVENTS = new Set(['usage-changed', 'usage-status', 'agent-limits-changed', 'settings-changed', 'voice:event', 'about-you-changed', 'simulators-changed', 'servers-changed', 'agents-setup-changed', 'owner_here', 'owner_left', 'remote-claude-ended', 'claude-account-changed', 'board-config-changed', 'store-saved']);
/**
 * A plan usage alert (worded in usage_alert.rs). Every Mac raises its own for the
 * account it is signed in to, so a remote's repeats ours. Told by its title: a
 * remote's server may be older than this app, and sends nothing else to know it by.
 */
const USAGE_ALERT = /^Claude (?:(?:session|week) running out|usage \d+%)$/;

function isUsageAlert(d: unknown): boolean {
  const a = d as { agentId?: unknown; title?: unknown } | null;
  return !a?.agentId && typeof a?.title === 'string' && USAGE_ALERT.test(a.title);
}

/** Confirm ids are per runtime, so a remote's are shifted into their own range. */
const CONFIRM_RANGE = 1_000_000_000;

interface ConfirmLike {
  id: number;
}

interface Listener {
  event: string;
  cb: (d: unknown) => void;
  /** Hands this connection's events to `cb` (the board confirms are merged). */
  wrap?: (connection: string) => (d: unknown) => void;
  offs: Map<string, () => void>;
  dead: boolean;
}

/** A linked terminal in use (`TermUse`); each runtime lists its own. */
interface TermUseLike {
  termId: string;
}

function isTermUses(v: unknown): v is TermUseLike[] {
  return Array.isArray(v) && v.every((u) => typeof (u as TermUseLike | null)?.termId === 'string');
}

/** A remote is not trusted to send its list in shape. */
function isConfirms(v: unknown): v is ConfirmLike[] {
  return Array.isArray(v) && v.every((c) => !!c && typeof c === 'object');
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
  /** Whose tab was last said to be on screen, and whether something covers it. */
  private watched = LOCAL;
  private overlay = false;
  /** Each remote's slot in the confirm id range (never reused). */
  private readonly slot = new Map<string, number>();
  private nextSlot = 1;
  private readonly confirmLists = new Map<string, ConfirmLike[]>();
  private readonly termUses = new Map<string, TermUseLike[]>();
  /**
   * This machine's tabs whose Claude runs on another Mac. That Mac shows them and
   * alerts for them; here they would only double it.
   */
  private readonly elsewhere = new Set<string>();
  /** This machine's other tabs, as last read. */
  private readonly shown = new Set<string>();
  /** Splits with such a tab in them, by workspace: saving the splits here must not lose them. */
  private readonly keptGroups = new Map<string, GroupLike[]>();
  /**
   * The Mac that runs Claude for a remote's new Claude chats (set by `RemotesService`);
   * undefined for the remote itself. It throws when that can't be told: the chat is not made.
   */
  runOn: (connection: string) => Promise<RunOn | undefined> = async () => undefined;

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
    if (!this.slot.has(id)) this.slot.set(id, this.nextSlot++);
    this.resyncSubs.set(
      id,
      t.resync$.subscribe(() => this.resync.next()),
    );
    for (const l of this.listeners) if (!LOCAL_ONLY_EVENTS.has(l.event)) void this.subscribe(l, id, t);
  }

  removeRemote(id: string): void {
    this.remotes.delete(id);
    if (this.watched === id) this.watched = LOCAL;
    this.resyncSubs.get(id)?.unsubscribe();
    this.resyncSubs.delete(id);
    for (const [k, v] of this.owner) if (v === id) this.owner.delete(k);
    if (this.confirmLists.delete(id)) this.emitConfirms();
    if (this.termUses.delete(id)) this.emitTermUses();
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
    if (method === 'board_confirms') return (await this.mergedConfirms()) as T;
    if (method === 'terminal_uses' && !(args as { connectionId?: string } | undefined)?.connectionId) return (await this.mergedTermUses()) as T;
    if (method === 'board_confirm_respond') return this.respondConfirm<T>(args as { id: number; allow: boolean });
    const a = (args ?? {}) as Record<string, unknown>;
    let connection: string;
    let sent = args;
    if (typeof a['connectionId'] === 'string') {
      connection = a['connectionId'];
      const { connectionId: _drop, ...rest } = a;
      sent = rest;
    } else {
      // A reorder names one machine's workspaces, so any of them says whose it is.
      const reordered = method === 'reorder_workspaces' ? (a['ids'] as string[])[0] : undefined;
      connection = this.connectionOf((a['workspaceId'] ?? a['terminalId'] ?? a['agentId'] ?? a['leadId'] ?? reordered) as string | undefined);
    }
    if (method === 'ticket_open_mock' && connection !== LOCAL) return (await this.openRemoteMock(connection, a)) as T;
    if (method === 'set_focused_agent') {
      // No tab: the machine that had it on screen is the one to tell.
      if (a['agentId'] == null) connection = this.watched;
      else this.watch(connection);
    }
    if (method === 'set_overlay_open') {
      this.overlay = a['open'] === true;
      if (this.watched !== LOCAL) this.tell(this.watched, method, a);
    }
    const claudeChat = method === 'create_agent' && a['kind'] === 'acp' && (a['acpAgent'] ?? 'claude') === 'claude';
    const runOn = claudeChat && connection !== LOCAL ? await this.runOn(connection) : undefined;
    if (runOn) sent = { ...sent, runOn };
    if (method === 'set_groups' && connection === LOCAL) sent = this.withKeptGroups(a);
    const result = await this.transport(connection).call<T>(method, sent);
    this.learn(method, connection, a, result);
    return result;
  }

  /** A remote's mock is not on this Mac: fetch its HTML there, open a sandboxed copy here. */
  private async openRemoteMock(connection: string, a: Record<string, unknown>): Promise<void> {
    const { workspaceId, id } = a;
    let html: string;
    try {
      html = await this.transport(connection).call<string>('ticket_mock_html', { workspaceId, id });
    } catch (e) {
      if (String(e instanceof Error ? e.message : e).startsWith('no such method')) throw new Error('Update hmux on the remote to open its mocks.');
      throw e;
    }
    await this.local.call('open_mock_html', { workspaceId, id, html });
  }

  /** The tab on screen is `connection`'s now: the one before must not take its own for watched. */
  private watch(connection: string): void {
    const before = this.watched;
    if (before === connection) return;
    this.watched = connection;
    this.tell(before, 'set_focused_agent', { agentId: null });
    if (connection !== LOCAL) this.tell(connection, 'set_overlay_open', { open: this.overlay });
  }

  /** What is on screen, to a machine that may be away. */
  private tell(connection: string, method: string, args: object): void {
    const t = connection === LOCAL ? this.local : this.remotes.get(connection);
    t?.call(method, args).catch(() => {});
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

  /** This machine's state without the tabs that another Mac shows. */
  private withoutElsewhere(state: StateLike): StateLike {
    this.elsewhere.clear();
    this.shown.clear();
    this.keptGroups.clear();
    const workspaces = state.workspaces.map((w) => {
      for (const a of w.agents ?? []) (a.runOn ? this.elsewhere : this.shown).add(a.id);
      const kept = (w.groups ?? []).filter((g) => leaves(g.tree).some((id) => this.elsewhere.has(id)));
      if (kept.length) this.keptGroups.set(w.id, kept);
      return {
        ...w,
        ...(w.agents ? { agents: w.agents.filter((a) => !a.runOn) } : {}),
        ...(w.groups ? { groups: w.groups.filter((g) => !kept.includes(g)) } : {}),
      };
    });
    return { ...state, workspaces };
  }

  /** A kept split goes when a tab of it was put in another here. */
  private withKeptGroups(args: Record<string, unknown>): object {
    const groups = args['groups'] as GroupLike[];
    const placed = new Set(groups.flatMap((g) => leaves(g.tree)));
    const kept = this.keptGroups.get(args['workspaceId'] as string) ?? [];
    return { ...args, groups: [...groups, ...kept.filter((g) => !leaves(g.tree).some((id) => placed.has(id)))] };
  }

  /** Whether this machine's alert is another Mac's to show. A tab made since the last read is looked up. */
  private async isElsewhere(agentId: string): Promise<boolean> {
    if (!this.elsewhere.has(agentId) && !this.shown.has(agentId)) {
      const state = await this.local.call<StateLike>('get_state').catch(() => null);
      if (state) this.withoutElsewhere(state);
    }
    return this.elsewhere.has(agentId);
  }

  private async mergedState(): Promise<StateLike> {
    const ids = [...this.remotes.keys()];
    const [local, ...rest] = await Promise.allSettled([
      this.local.call<StateLike>('get_state'),
      ...ids.map((id) => this.remotes.get(id)!.call<StateLike>('get_state')),
    ]);
    if (local.status === 'rejected') throw local.reason;
    const here = this.withoutElsewhere(local.value);
    const workspaces = [...here.workspaces];
    const heats = [...(local.value.heats ?? [])];
    ids.forEach((id, i) => {
      const r = rest[i];
      if (r.status !== 'fulfilled') return; // down: its workspaces drop out
      heats.push(...(r.value.heats ?? []));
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
    return { ...local.value, workspaces, heats, selectedWorkspaceId: selected };
  }

  async on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    const l: Listener = { event, cb: cb as (d: unknown) => void, offs: new Map(), dead: false };
    if (event === 'board-confirms') {
      l.wrap = (connection) => (d) => {
        const confirms = (d as { confirms?: unknown } | null)?.confirms;
        if (!isConfirms(confirms)) return;
        this.confirmLists.set(connection, confirms);
        this.emitConfirms(l);
      };
    }
    if (event === 'terminals-changed') {
      l.wrap = (connection) => (d) => {
        if (!isTermUses(d)) return;
        this.termUses.set(connection, d);
        this.emitTermUses(l);
      };
    }
    if (event === 'agent-toast') {
      l.wrap = (connection) => (d) => {
        if (connection !== LOCAL && isUsageAlert(d)) return;
        const id = (d as { agentId?: unknown } | null)?.agentId;
        if (connection !== LOCAL || typeof id !== 'string' || this.shown.has(id)) return l.cb(d);
        void this.isElsewhere(id).then((skip) => {
          if (!skip && !l.dead) l.cb(d);
        });
      };
    }
    if (event === 'remote-banner') {
      l.wrap = (connection) => (d) => {
        if (connection === LOCAL || !isUsageAlert(d)) l.cb(d);
      };
    }
    this.listeners.add(l);
    await Promise.all([
      this.subscribe(l, LOCAL, this.local),
      ...(LOCAL_ONLY_EVENTS.has(event) ? [] : [...this.remotes].map(([id, t]) => this.subscribe(l, id, t))),
    ]);
    return () => {
      l.dead = true;
      this.listeners.delete(l);
      for (const off of l.offs.values()) off();
      l.offs.clear();
    };
  }

  private async subscribe(l: Listener, id: string, t: Transport): Promise<void> {
    const off = await t.on(l.event, l.wrap ? l.wrap(id) : l.cb);
    if (l.dead || (id !== LOCAL && !this.remotes.has(id))) off();
    else l.offs.set(id, off);
  }

  private encode(connection: string, c: ConfirmLike): ConfirmLike {
    const slot = connection === LOCAL ? 0 : (this.slot.get(connection) ?? 0);
    return { ...c, id: slot * CONFIRM_RANGE + c.id };
  }

  private union(): ConfirmLike[] {
    const out: ConfirmLike[] = [];
    for (const [connection, list] of this.confirmLists) for (const c of list) out.push(this.encode(connection, c));
    return out.sort((a, b) => a.id - b.id);
  }

  private emitConfirms(only?: Listener): void {
    const e = { confirms: this.union() };
    for (const l of only ? [only] : this.listeners) if (l.event === 'board-confirms') l.cb(e);
  }

  private async mergedConfirms(): Promise<ConfirmLike[]> {
    const conns: [string, Transport][] = [[LOCAL, this.local], ...this.remotes];
    const results = await Promise.allSettled(conns.map(([, t]) => t.call<ConfirmLike[]>('board_confirms')));
    conns.forEach(([id], i) => {
      const r = results[i];
      if (r.status === 'fulfilled' && isConfirms(r.value)) this.confirmLists.set(id, r.value);
      else if (id !== LOCAL) this.confirmLists.delete(id); // down: its confirms drop out
    });
    if (results[0].status === 'rejected') throw results[0].reason;
    return this.union();
  }

  private emitTermUses(only?: Listener): void {
    const all = [...this.termUses.values()].flat();
    for (const l of only ? [only] : this.listeners) if (l.event === 'terminals-changed') l.cb(all);
  }

  private async mergedTermUses(): Promise<TermUseLike[]> {
    const conns: [string, Transport][] = [[LOCAL, this.local], ...this.remotes];
    const results = await Promise.allSettled(conns.map(([, t]) => t.call<unknown>('terminal_uses')));
    conns.forEach(([id], i) => {
      const r = results[i];
      if (r.status === 'fulfilled' && isTermUses(r.value)) this.termUses.set(id, r.value);
      else this.termUses.delete(id); // down, or from before linked terminals
    });
    if (results[0].status === 'rejected') throw results[0].reason;
    return [...this.termUses.values()].flat();
  }

  private respondConfirm<T>(a: { id: number; allow: boolean }): Promise<T> {
    const slot = Math.floor(a.id / CONFIRM_RANGE);
    const connection = slot === 0 ? LOCAL : [...this.slot].find(([, s]) => s === slot)?.[0];
    if (!connection) return Promise.reject('That request is no longer open.');
    return this.transport(connection).call<T>('board_confirm_respond', { ...a, id: a.id - slot * CONFIRM_RANGE });
  }

  /** Simulators are this Mac's only. */
  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
    return this.local.openSim(udid, maxHeight, onMsg);
  }

  openPty(
    agentId: string,
    cols: number,
    rows: number,
    onBytes: (b: Uint8Array) => void,
    wanted?: () => boolean,
  ): Promise<PtyHandle> {
    return this.transport(this.connectionOf(agentId)).openPty(agentId, cols, rows, onBytes, wanted);
  }
}

