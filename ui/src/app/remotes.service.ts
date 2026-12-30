import { Injectable, InjectionToken, inject, signal } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';
import type { AcpStateEvent, RunOn, SettingsDto } from './api.service';
import { ClaudeHere, HereFailure, Install } from './claude-here.service';
import { ConnState, Transport } from './transport';
import { DEFAULT_SETTINGS } from './settings';
import { RoutingTransport } from './transport-routing';
import { WsTransport } from './transport-ws';

export interface RemoteDto {
  id: string;
  name: string;
  sshHost: string;
  sshUser?: string;
  daemonPort: number;
  /** Claude for this remote's new tabs runs on this Mac. */
  claudeHere?: boolean;
}
export interface RemoteInput {
  name: string;
  sshHost: string;
  sshUser?: string;
  daemonPort: number;
  /** Absent: off for a new remote, unchanged for a saved one. */
  claudeHere?: boolean;
}
/** A tab of a remote waiting for this Mac's Claude. Holds a token: passed on, never logged or kept. */
interface Wanted {
  agentId: string;
}
/** `remote-claude-ended`: a Claude run here for a remote is over. */
interface Ended {
  remoteId: string;
  agentId: string;
  reason: Exclude<HereFailure['reason'], 'start'>;
  detail?: string;
}
/** What the chip shows: the link, or why there is none. */
export interface RemoteStatus {
  state: ConnState;
  /** A refused handshake or a missing token: retrying will not help. */
  error?: string;
}

interface Link extends Transport {
  connect(): void;
  close(): void;
  /** Tell the remote whether this window is in front: a tab on screen in it is then seen. */
  setActive(active: boolean): void;
  readonly failure: string | null;
}
/** Makes the WebSocket transport for a tunnel's local port (replaced in tests). */
export const REMOTE_LINK = new InjectionToken<(port: number, token: string) => Link>('remote link', {
  providedIn: 'root',
  factory: () => (port, token) => new WsTransport({ url: `ws://127.0.0.1:${port}`, token }),
});

/** How long a test waits for the daemon's answer. */
const TEST_MS = 10_000;
/** How long a new chat waits for its remote to say whether its Claude can run here. */
const SUPPORT_MS = 10_000;

function sameAddress(a: RemoteDto, b: RemoteDto): boolean {
  return a.sshHost === b.sshHost && (a.sshUser ?? '') === (b.sshUser ?? '') && a.daemonPort === b.daemonPort;
}

/** The remotes this app knows, and a live link to each. */
@Injectable({ providedIn: 'root' })
export class RemotesService {
  private readonly router = inject(RoutingTransport);
  private readonly makeLink = inject(REMOTE_LINK);
  private readonly links = new Map<string, Link>();
  /** Per remote, raised as its link is dropped: a connect still waiting then is overtaken. */
  private readonly turns = new Map<string, number>();
  private readonly here = inject(ClaudeHere);
  /** Remotes still to be told of an account change here, each with the change's number. */
  private readonly owed = new Map<string, number>();
  private changes = 0;

  readonly remotes = signal<RemoteDto[]>([]);
  readonly status = signal<Record<string, RemoteStatus>>({});
  /** Whether each remote can have its Claude run here; absent until it has said. */
  readonly supportsClaudeHere = signal<Record<string, boolean>>({});

  constructor() {
    this.router.runOn = (id) => this.runOn(id);
  }

  /**
   * Where a new Claude chat on this remote runs. A remote set to this Mac that has not
   * said yet whether it can (it just connected) is asked: running it there by mistake
   * would use the remote's account.
   */
  private async runOn(id: string): Promise<RunOn | undefined> {
    const remote = this.remotes().find((r) => r.id === id);
    if (!remote?.claudeHere) return undefined;
    const link = this.links.get(id);
    if (link && this.supportsClaudeHere()[id] === undefined) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<null>((done) => (timer = setTimeout(() => done(null), SUPPORT_MS)));
      await Promise.race([this.wanted(id, link), late]).finally(() => clearTimeout(timer));
    }
    const install = this.here.install();
    const supports = this.supportsClaudeHere()[id];
    if (!install || supports === undefined) throw `Couldn't check whether ${remote.name} can run Claude on this Mac. Try again.`;
    return supports ? { appId: install.id, name: install.name } : undefined;
  }

  /** New Claude chats on this remote run their Claude on this Mac. */
  claudeHere(connectionId: string): boolean {
    return this.supportsClaudeHere()[connectionId] === true && !!this.remotes().find((r) => r.id === connectionId)?.claudeHere;
  }

  /** Load the list and bring every remote up. A failure shows on its chip only. */
  async init(): Promise<void> {
    window.addEventListener('focus', () => this.sayActive(true));
    window.addEventListener('blur', () => this.sayActive(false));
    // Before any remote connects: what waits there is asked for by this id.
    try {
      this.here.install.set((await invoke<Install>('app_install_id')) ?? null);
      await this.router.on<Ended>('remote-claude-ended', (e) => this.ended(e));
      await this.router.on('claude-account-changed', () => this.accountChanged());
      await this.router.on<SettingsDto>('settings-changed', (s) => {
        for (const link of this.links.values()) this.sendCompaction(link, s);
      });
    } catch {
      /* no app around the page: nothing runs here */
    }
    try {
      this.remotes.set(await invoke<RemoteDto[]>('remotes_list'));
    } catch {
      return;
    }
    await Promise.all(this.remotes().map((r) => this.connect(r.id)));
  }

  async add(input: RemoteInput, token: string): Promise<RemoteDto> {
    const r = await invoke<RemoteDto>('remote_add', { input, token });
    this.remotes.update((l) => [...l, r]);
    void this.connect(r.id);
    return r;
  }

  /**
   * Only a new address or token makes a new link: the app dropped the tunnel then,
   * and says so, since this window's list may be behind.
   */
  async update(id: string, input: RemoteInput, token?: string): Promise<RemoteDto> {
    const { dropped, ...r } = await invoke<RemoteDto & { dropped?: boolean }>('remote_update', { id, input, token: token ?? null });
    const old = this.remotes().find((x) => x.id === id);
    this.remotes.update((l) => l.map((x) => (x.id === id ? r : x)));
    const link = this.links.get(id);
    if (dropped || token?.trim() || !old || !sameAddress(old, r)) void this.connect(id);
    // Tabs may wait since it was off.
    else if (link && r.claudeHere && !old.claudeHere) void this.startWaiting(id, link);
    return r;
  }

  /** The record as saved now, since this window's list may be behind; none once removed. */
  async saved(id: string): Promise<RemoteDto | undefined> {
    return (await invoke<RemoteDto[]>('remotes_list')).find((r) => r.id === id);
  }

  /** Change only where a remote's Claude runs. The saved remote is read first. */
  async setClaudeHere(id: string, claudeHere: boolean): Promise<void> {
    const saved = await this.saved(id);
    if (!saved) throw new Error('it was removed from hmux in another window');
    const { id: _id, ...input } = saved;
    await this.update(id, { ...input, claudeHere });
  }

  /** Host aliases of this Mac's ssh config; none where there is no app. */
  async sshHosts(): Promise<string[]> {
    try {
      return (await invoke<string[]>('ssh_config_hosts')) ?? [];
    } catch {
      return [];
    }
  }

  async remove(id: string): Promise<void> {
    await invoke('remote_remove', { id });
    this.drop(id);
    this.owed.delete(id);
    this.remotes.update((l) => l.filter((x) => x.id !== id));
    this.status.update(({ [id]: _gone, ...rest }) => rest);
    this.router.notifyResync();
  }

  private drop(id: string): void {
    this.turns.set(id, (this.turns.get(id) ?? 0) + 1);
    this.links.get(id)?.close();
    this.links.delete(id);
    this.router.removeRemote(id);
    this.supportsClaudeHere.update(({ [id]: _gone, ...rest }) => rest);
  }

  /** Not said by a phone, which has no install id: it is no window that a tab stays open in. */
  private sayActive(active: boolean, only?: Link): void {
    if (!this.here.install()) return;
    for (const link of only ? [only] : this.links.values()) link.setActive(active);
  }

  private set(id: string, s: RemoteStatus): void {
    this.status.update((m) => ({ ...m, [id]: s }));
  }

  /** Open the tunnel, then the socket; the chip follows the socket. */
  async connect(id: string): Promise<void> {
    this.drop(id);
    const turn = this.turns.get(id);
    this.set(id, { state: 'reconnecting' });
    let conn: { port: number; token: string };
    try {
      conn = await invoke<{ port: number; token: string }>('remote_connect', { id });
    } catch (e) {
      if (this.turns.get(id) === turn) this.set(id, { state: 'offline', error: String(e) });
      return;
    }
    if (this.turns.get(id) !== turn) return;
    const link = this.makeLink(conn.port, conn.token);
    this.links.set(id, link);
    this.router.addRemote(id, link);
    // Heard on the link itself, so it counts for this remote only.
    void link.on<{ appId: string; agentId: string }>('claude-wanted', (e) => {
      if (this.links.get(id) !== link || !e || e.appId !== this.here.install()?.id) return;
      this.here.retry(e.agentId);
      void this.start(id, link, e.agentId);
    });
    void link.on<AcpStateEvent>('acp-state', (e) => {
      // The remote is not trusted to send one in shape.
      const type = e?.state?.type;
      if (type === 'ready' || type === 'running') this.here.clear(e.agentId);
    });
    let seenUp = false;
    link.state$.subscribe((state) => {
      if (this.links.get(id) !== link) return;
      this.set(id, link.failure ? { state, error: link.failure } : { state });
      // Once the link has subscribed too, so a tab that starts waiting meanwhile is heard.
      if (state === 'connected') {
        // Each time: it may be an older one, or one another Mac told since.
        void this.tellCompaction(link);
        // Only a yes: a no would take back what the remote's own window says.
        if (document.hasFocus()) this.sayActive(true, link);
        // The reload first: it replaces bridges, and a Claude started before it could be for one it ends.
        queueMicrotask(() => void this.reloadOwed(id, link).then(() => this.startWaiting(id, link)));
      }
      if (state === 'connected' && !seenUp) {
        seenUp = true;
        this.router.notifyResync();
      }
    });
    link.connect();
  }

  private async tellCompaction(link: Link): Promise<void> {
    try {
      this.sendCompaction(link, await this.router.call<SettingsDto>('get_settings'));
    } catch {
      /* unread settings are only defaults: the remote keeps what it has */
    }
  }

  /**
   * The remote works out the context percentage, and compacts, for the tabs whose
   * Claude runs here, so it is told how this app is set. A headless server takes it
   * for its own tabs too; another Mac keeps its own Settings.
   */
  private sendCompaction(link: Link, s: SettingsDto): void {
    const appId = this.here.install()?.id;
    if (!appId) return; // a phone: it runs no Claude and has no say
    const args = {
      appId,
      autoCompact: s.autoCompact ?? true,
      autoCompactThreshold: s.autoCompactThreshold ?? DEFAULT_SETTINGS.autoCompactThreshold,
      contextWindow: s.contextWindow ?? null,
    };
    // One too old to know this keeps its own.
    void link.call('set_compaction', args).catch(() => {});
  }

  /** The tabs of a remote that wait for this Mac now; null when it can't say. */
  private async wanted(id: string, link: Link): Promise<Wanted[] | null> {
    const appId = this.here.install()?.id;
    if (!appId) return null;
    let list: Wanted[] = [];
    let supports = true;
    try {
      const answer = await link.call<unknown>('claude_wanted', { appId });
      // The remote is not trusted to answer in shape.
      if (Array.isArray(answer) && answer.every((w) => w && typeof w === 'object')) list = answer;
    } catch (e) {
      // Anything else (a lost link) says nothing about what it knows.
      if (!String(e).startsWith('no such method')) return null;
      supports = false;
    }
    if (this.links.get(id) !== link) return null;
    this.supportsClaudeHere.update((m) => ({ ...m, [id]: supports }));
    return list;
  }

  private async startWaiting(id: string, link: Link): Promise<void> {
    const list = (await this.wanted(id, link)) ?? [];
    await Promise.all(list.map((w) => this.start(id, link, w.agentId)));
  }

  /** Asks again just before starting: a second start would replace a Claude that has joined. */
  private async start(id: string, link: Link, agentId: string): Promise<void> {
    const wanted = (await this.wanted(id, link))?.find((w) => w.agentId === agentId);
    if (!wanted) return;
    this.here.retry(agentId);
    try {
      // False: the app ran nothing, so why the last start failed still holds.
      const ran = await invoke<boolean>('remote_claude_start', { id, wanted });
      if (ran !== false && this.here.failures()[agentId]?.reason === 'start') this.here.clear(agentId);
    } catch (e) {
      this.here.fail(agentId, { reason: 'start', detail: String(e) });
    }
  }

  /**
   * This Mac's Claude account changed: each remote is to reload the tabs run
   * here. Owed until it answers, since one that can't be reached now may still
   * have a Claude running here. Every window asks; the remote reloads once.
   */
  private accountChanged(): void {
    const change = ++this.changes;
    for (const { id } of this.remotes()) {
      this.owed.set(id, change);
      const link = this.links.get(id);
      if (link) void this.reloadOwed(id, link);
    }
  }

  private async reloadOwed(id: string, link: Link): Promise<void> {
    const appId = this.here.install()?.id;
    const change = this.owed.get(id);
    if (!appId || change === undefined) return;
    try {
      await link.call('claude_here_reload', { appId });
    } catch (e) {
      // One too old to know this runs nothing here; anything else is asked again.
      if (!String(e).startsWith('no such method')) return;
    }
    if (this.owed.get(id) === change) this.owed.delete(id);
  }

  /** Every window hears it, so it may repeat. The remote gets the reason only. */
  private ended({ remoteId, agentId, reason, detail }: Ended): void {
    // A lost link the remote sees by itself.
    if (reason !== 'link_lost') void this.links.get(remoteId)?.call('claude_here_failed', { agentId, reason }).catch(() => {});
    this.here.fail(agentId, { reason, detail });
  }

  /**
   * Test a remote: resolves with an error text, or null when it works.
   * `onTunnel` runs once the SSH tunnel is up, before the daemon is asked.
   * A link that is up is asked as it is; any other is made anew.
   */
  async test(id: string, onTunnel?: () => void): Promise<string | null> {
    if (this.status()[id]?.state !== 'connected') await this.connect(id);
    const link = this.links.get(id);
    if (!link) return this.status()[id]?.error ?? 'could not connect';
    onTunnel?.();
    // A hung link takes far longer to be noticed. It is left as it is: only the test ends.
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<never>((_, reject) => {
      const name = this.remotes().find((r) => r.id === id)?.name ?? 'The remote';
      timer = setTimeout(() => reject(`${name} didn't answer within ${TEST_MS / 1000} seconds`), TEST_MS);
    });
    try {
      await Promise.race([link.call('get_state'), late]);
      return null;
    } catch (e) {
      return String(e);
    } finally {
      clearTimeout(timer);
    }
  }
}
