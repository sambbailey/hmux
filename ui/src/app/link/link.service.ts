import { computed, effect, inject, Injectable, Signal, signal, untracked } from '@angular/core';
import { FileChangeDto, TicketState, UnlinkedPairDto, WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { RemotesService } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';

/** The calls a linked workspace makes, to this Mac's server and to the remote's. */
export const LINK_CALLS = [
  'link_info',
  'link_identity',
  'link_identity_fill',
  'link_remove',
  'link_forget',
  'link_options',
  'link_set',
  'link_fetch',
  'link_send',
  'link_receive',
  'link_tickets',
  'link_state',
  'link_bring_in',
  'link_undo',
  'link_push',
  'link_dismiss',
  'link_fix',
  'link_here',
  'link_changes',
  'link_base_ready',
] as const;

export type LinkOptions = Partial<Pick<WorkspaceLinkDto, 'autoBringIn' | 'pushAfter' | 'newOnRemote' | 'shareSettings' | 'numbered'>>;

export interface LinkTicket {
  id: number;
  label: string;
  title: string;
  mergeSha: string;
  additions: number;
  deletions: number;
}
export type LinkPhase = 'idle' | 'bringingIn' | 'checking' | 'pushing';
export type LinkOutcome =
  | { kind: 'done'; tickets: number; pushed: boolean }
  | { kind: 'clash'; paths: string[] }
  | { kind: 'dirty'; paths: string[]; on?: string }
  | { kind: 'checksFailed'; outputTail: string }
  | { kind: 'pushFailed'; message: string }
  | { kind: 'failed'; message: string };
export interface LinkState {
  phase: LinkPhase;
  /** The base branch: "master" in the copy. */
  base: string;
  tip: string | null;
  tickets: LinkTicket[];
  otherCommits: number;
  additions: number;
  deletions: number;
  rewritten: boolean;
  /** The fetched tip is work the owner undid: not brought in by itself. */
  skipped: boolean;
  outcome: LinkOutcome | null;
  /** The open ticket that brings the work in. An older server sends none. */
  fixing?: { id: number; label: string; state: TicketState } | null;
  undo: { before: string; after: string; tickets: number } | null;
  aheadOfOrigin: number | null;
}
export interface LinkInfo {
  path: string;
  base: string | null;
  isRepo: boolean;
  trusted: boolean;
}
/** The git name and email of a repo. */
interface GitIdentity {
  name?: string | null;
  email?: string | null;
}
/** What the remote did with each: it had it, it was copied there, or neither machine has it. */
type IdentityFill = Record<'name' | 'email', 'had' | 'copied' | 'missing'>;
export interface LastSeen {
  at: number;
  running: number;
}
type Received = { kind: 'upToDate' } | { kind: 'merged'; tip: string } | { kind: 'clash'; paths: string[] } | { kind: 'dirty'; paths: string[] };

/** Several changes on the remote at once are one fetch. */
const BURST_MS = 1_000;
/** The remote asks a Mac it heard from in the last 90 s. */
const HERE_MS = 60_000;

interface Linked {
  id: string;
  link: WorkspaceLinkDto;
}

/**
 * The linked workspaces of this Mac. The page is connected to both machines,
 * so it passes what one side needs from the other: the remote's merged
 * tickets to the Mac, and the Mac's sent commit back to the remote.
 */
@Injectable({ providedIn: 'root' })
export class LinkService {
  private readonly router = inject(RoutingTransport);
  private readonly remotes = inject(RemotesService);
  private readonly store = inject(WorkspaceStore);

  private readonly states = signal<Record<string, LinkState>>({});
  /** What this page saw go wrong: a fetch, or a send the remote could not merge. */
  private readonly problems = signal<Record<string, LinkOutcome>>({});
  private readonly seen = signal<Record<string, LastSeen>>({});
  private readonly tickets = new Map<string, LinkTicket[]>();
  private readonly running = new Map<string, number>();
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private readonly collecting = new Map<string, Promise<void>>();
  /** `workspace tip` pairs already brought in by itself. */
  private readonly tried = new Set<string>();
  /** The newest look at each workspace; an older answer is dropped. */
  private readonly looks = new Map<string, number>();
  /** The tip whose rewritten history the owner accepted. */
  private readonly accepted = new Map<string, string>();
  /** Workspaces whose done outcome has been sent back. */
  private readonly sentBack = new Set<string>();
  private up = new Set<string>();

  private readonly linked = computed<Linked[]>(
    () => this.store.workspaces().filter((w): w is WorkspaceDto & { link: WorkspaceLinkDto } => !w.connectionId && !!w.link).map((w) => ({ id: w.id, link: w.link })),
    { equal: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );
  /** Ids of the remotes connected now. */
  readonly connected = computed(
    () => Object.entries(this.remotes.status()).filter(([, s]) => s.state === 'connected').map(([id]) => id),
    { equal: (a, b) => a.join() === b.join() },
  );

  private readonly views = new Map<string, Signal<LinkState | null>>();
  private readonly onlines = new Map<string, Signal<boolean>>();
  private readonly seens = new Map<string, Signal<LastSeen | null>>();

  constructor() {
    let known = '';
    effect(() => {
      const linked = this.linked();
      const up = new Set(this.connected());
      untracked(() => {
        for (const l of linked) {
          const came = up.has(l.link.remoteId) && !this.up.has(l.link.remoteId);
          const went = !up.has(l.link.remoteId) && this.up.has(l.link.remoteId);
          const fresh = !known.includes(`|${l.id}:${l.link.remoteId}|`);
          if (went) this.seen.update((s) => ({ ...s, [l.id]: { at: Date.now(), running: this.running.get(l.id) ?? 0 } }));
          if (came || (fresh && up.has(l.link.remoteId))) {
            this.here(l);
            void this.collect(l.id);
          } else if (fresh) {
            void this.refresh(l.id);
          }
        }
        known = linked.map((l) => `|${l.id}:${l.link.remoteId}|`).join('');
        this.up = up;
      });
    });
    setInterval(() => {
      for (const l of this.linked()) if (this.up.has(l.link.remoteId)) this.here(l);
    }, HERE_MS);
    void this.router.on<{ workspaceId: string }>('board-changed', (e) => {
      for (const l of this.linked()) {
        if (l.link.remoteWorkspaceId === e.workspaceId) this.soon(l.id);
        // The fix ticket moved on, landed or was deleted.
        else if (l.id === e.workspaceId && this.states()[l.id]?.fixing) this.soon(l.id, 'refresh');
      }
    });
    void this.router.on<{ workspaceId: string }>('link-changed', (e) => {
      if (this.find(e.workspaceId)) void this.refresh(e.workspaceId);
    });
    void this.router.on<{ workspaceId: string; nonce: number }>('link-wants-base', (e) => void this.answer(e));
  }

  /** Null: not linked, or not looked at yet. */
  state(workspaceId: string): Signal<LinkState | null> {
    return cached(this.views, workspaceId, () =>
      computed(() => {
        const s = this.states()[workspaceId];
        if (!s || !this.linked().some((l) => l.id === workspaceId)) return null;
        const problem = this.problems()[workspaceId];
        return problem && s.phase === 'idle' ? { ...s, outcome: problem } : s;
      }),
    );
  }

  online(workspaceId: string): Signal<boolean> {
    return cached(this.onlines, workspaceId, () => computed(() => this.connected().includes(this.find(workspaceId)?.link.remoteId ?? '')));
  }

  lastSeen(workspaceId: string): Signal<LastSeen | null> {
    return cached(this.seens, workspaceId, () => computed(() => this.seen()[workspaceId] ?? null));
  }

  async candidates(remoteId: string): Promise<WorkspaceDto[]> {
    const s = await this.router.call<{ workspaces: WorkspaceDto[] }>('get_state', { connectionId: remoteId });
    // `get_state` through the router is every machine's: keep that one's.
    return s.workspaces.filter((w) => w.connectionId === remoteId);
  }

  /** Resolves with what the owner should still do, if anything: the link itself worked. */
  async link(workspaceId: string, remoteId: string, remoteWorkspaceId: string): Promise<string | null> {
    const end = await this.end(remoteId, remoteWorkspaceId);
    await this.mac('link_set', { workspaceId, end, remoteWorkspaceId });
    // Pin the remote's base too, so a branch checked out there later is not taken for reviewed work.
    if (end.base) await this.router.call('board_config_set', { connectionId: remoteId, workspaceId: remoteWorkspaceId, partial: { base_branch: end.base } }).catch(() => {});
    return this.identity(workspaceId, end.name, remoteId, remoteWorkspaceId);
  }

  /**
   * A ticket merge on the remote commits there, which fails where git has no name or email: give it
   * the Mac's, where it has none. Only after the link worked, so a refused link changes nothing there.
   */
  private async identity(workspaceId: string, remoteName: string, remoteId: string, remoteWorkspaceId: string): Promise<string | null> {
    try {
      const mine = (await this.mac<GitIdentity | null>('link_identity', { workspaceId })) ?? {};
      const got = await this.remote<IdentityFill | null>(remoteId, 'link_identity_fill', { workspaceId: remoteWorkspaceId, name: mine.name ?? null, email: mine.email ?? null });
      const missing = (['name', 'email'] as const).filter((k) => got?.[k] === 'missing');
      return missing.length ? identityNote(remoteName, missing) : null;
    } catch (e) {
      // An older remote can't check, and links all the same.
      return olderRemote(e) ? null : `Linked, but git's name and email on ${remoteName} could not be checked: ${text(e)}`;
    }
  }

  async unlink(id: string): Promise<void> {
    await this.mac('link_remove', { workspaceId: id });
    this.states.update(({ [id]: _, ...rest }) => rest);
    this.clear(id);
  }

  /** Forget a remote unlinked earlier, once its moves are finished. */
  async forget(id: string, pair: UnlinkedPairDto): Promise<void> {
    await this.mac('link_forget', { workspaceId: id, remoteId: pair.remoteId, remoteWorkspaceId: pair.remoteWorkspaceId });
  }

  async options(id: string, o: LinkOptions): Promise<void> {
    await this.mac('link_options', { workspaceId: id, ...o });
  }

  async bringIn(id: string, acceptRewritten = false): Promise<void> {
    const problem = this.problems()[id];
    const l = this.find(id);
    this.clear(id);
    // What stopped is on the remote: the Mac has the work, so send it again.
    if (problem?.kind === 'dirty' && problem.on && l) return this.send(l);
    if (l && this.up.has(l.link.remoteId)) {
      await this.collect(id);
      // A fetch that failed: an older tip must not come in under its message.
      if (this.problems()[id]) return;
    }
    const tip = this.states()[id]?.tip;
    if (acceptRewritten && tip) this.accepted.set(id, tip);
    const accept = acceptRewritten || (!!tip && this.accepted.get(id) === tip);
    await this.run(id, () => this.mac('link_bring_in', { workspaceId: id, acceptRewritten: accept }));
  }

  async undo(id: string): Promise<void> {
    await this.run(id, () => this.mac('link_undo', { workspaceId: id }));
    this.sentBack.delete(id);
  }

  async push(id: string): Promise<void> {
    await this.run(id, () => this.mac('link_push', { workspaceId: id }));
  }

  async fix(id: string): Promise<number> {
    const acceptRewritten = this.states()[id]?.rewritten ?? false;
    try {
      const { ticketId } = await this.mac<{ ticketId: number }>('link_fix', { workspaceId: id, acceptRewritten });
      return ticketId;
    } catch (e) {
      this.problem(id, { kind: 'failed', message: text(e) });
      throw e;
    }
  }

  /** Look again: the Git view may have committed or pushed since. */
  reread(id: string): Promise<void> {
    return this.refresh(id);
  }

  async dismiss(id: string): Promise<void> {
    this.clear(id);
    await this.mac('link_dismiss', { workspaceId: id });
  }

  /** The files the remote's base changes, for See changes. */
  changes(id: string): Promise<FileChangeDto[]> {
    return this.mac<FileChangeDto[]>('link_changes', { workspaceId: id });
  }

  /** Fetch what the remote has merged, one look at a time. */
  collect(id: string): Promise<void> {
    const busy = this.collecting.get(id);
    if (busy) return busy;
    const look = this.look(id).finally(() => this.collecting.delete(id));
    this.collecting.set(id, look);
    return look;
  }

  private async look(id: string): Promise<void> {
    const l = this.find(id);
    if (!l) return;
    const { remoteId, remoteWorkspaceId } = l.link;
    try {
      const end = await this.end(remoteId, remoteWorkspaceId);
      const tickets = await this.remote<LinkTicket[]>(remoteId, 'link_tickets', { workspaceId: remoteWorkspaceId });
      this.tickets.set(id, tickets);
      await this.remote<{ workspaceId: string; state: string }[]>(remoteId, 'open_tickets', {}).then(
        (open) => this.running.set(id, open.filter((t) => t.workspaceId === remoteWorkspaceId && t.state === 'in_progress').length),
        () => {},
      );
      await this.mac('link_fetch', { workspaceId: id, end });
      this.clear(id);
    } catch (e) {
      // A remote that dropped is shown as offline, not as a failure.
      if (this.up.has(remoteId)) this.problem(id, { kind: 'failed', message: text(e) });
    }
    await this.refresh(id);
  }

  private async refresh(id: string): Promise<void> {
    const look = (this.looks.get(id) ?? 0) + 1;
    this.looks.set(id, look);
    try {
      const state = await this.mac<LinkState | null>('link_state', { workspaceId: id, tickets: this.tickets.get(id) ?? [] });
      if (!state || this.looks.get(id) !== look) return;
      this.states.update((all) => ({ ...all, [id]: state }));
      this.after(id, state);
    } catch {
      // An untrusted or vanished folder: there is nothing to show.
    }
  }

  private after(id: string, state: LinkState): void {
    const l = this.find(id);
    if (!l) return;
    if (state.outcome?.kind === 'done') {
      if (!this.sentBack.has(id) && this.up.has(l.link.remoteId)) {
        this.sentBack.add(id);
        void this.send(l);
      }
    } else if (state.phase !== 'idle') {
      this.sentBack.delete(id);
    }
    const waiting = state.tickets.length + state.otherCommits;
    if (!l.link.autoBringIn || !this.up.has(l.link.remoteId) || state.phase !== 'idle') return;
    // A fix ticket is on it: newer work comes in once that has landed.
    if (!state.tip || !waiting || state.rewritten || state.skipped || state.fixing) return;
    if (state.outcome && state.outcome.kind !== 'done') return;
    const key = `${id} ${state.tip}`;
    if (this.tried.has(key)) return;
    this.tried.add(key);
    void this.run(id, () => this.mac('link_bring_in', { workspaceId: id, acceptRewritten: false }));
  }

  /** The Mac's base to the remote, which merges it unless that clashes. */
  private async send(l: Linked): Promise<void> {
    const { remoteId, remoteWorkspaceId } = l.link;
    try {
      const end = await this.end(remoteId, remoteWorkspaceId);
      const { sha } = await this.mac<{ sha: string }>('link_send', { workspaceId: l.id, end });
      const got = await this.remote<Received>(remoteId, 'link_receive', { workspaceId: remoteWorkspaceId, sha });
      if (got?.kind === 'clash') this.problem(l.id, got);
      if (got?.kind === 'dirty') this.problem(l.id, { ...got, on: l.link.remoteName });
    } catch {
      // The remote carries on from what it has.
    }
  }

  private async answer(e: { workspaceId: string; nonce: number }): Promise<void> {
    const l = this.linked().find((x) => x.link.remoteWorkspaceId === e.workspaceId);
    if (!l) return;
    try {
      await this.send(l);
    } finally {
      await this.remote(l.link.remoteId, 'link_base_ready', { workspaceId: e.workspaceId, nonce: e.nonce }).catch(() => {});
    }
  }

  private async end(remoteId: string, remoteWorkspaceId: string) {
    const r = this.remotes.remotes().find((x) => x.id === remoteId);
    if (!r) throw 'That remote is gone. Add it again in Settings › Remotes.';
    let info: LinkInfo;
    try {
      info = await this.remote<LinkInfo>(remoteId, 'link_info', { workspaceId: remoteWorkspaceId });
    } catch (e) {
      throw olderRemote(e) ? `Update hmux on ${r.name} to link it.` : text(e);
    }
    return { remoteId, name: r.name, sshHost: r.sshHost, sshUser: r.sshUser, path: info.path, base: info.base ?? '', isRepo: info.isRepo, trusted: info.trusted };
  }

  private here(l: Linked): void {
    void this.remote(l.link.remoteId, 'link_here', { workspaceId: l.link.remoteWorkspaceId }).catch(() => {});
  }

  private soon(id: string, what: 'collect' | 'refresh' = 'collect'): void {
    const key = `${what} ${id}`;
    if (this.timers.has(key)) return;
    this.timers.set(
      key,
      setTimeout(() => {
        this.timers.delete(key);
        void this[what](id);
      }, BURST_MS),
    );
  }

  /** A refused action is shown on the card. */
  private async run(id: string, f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
    } catch (e) {
      this.problem(id, { kind: 'failed', message: text(e) });
    }
    await this.refresh(id);
  }

  private problem(id: string, o: LinkOutcome): void {
    this.problems.update((p) => ({ ...p, [id]: o }));
  }

  private clear(id: string): void {
    this.problems.update(({ [id]: _, ...rest }) => rest);
  }

  private find(id: string): Linked | undefined {
    return this.linked().find((l) => l.id === id);
  }

  private mac<T = void>(method: (typeof LINK_CALLS)[number], args: object): Promise<T> {
    return this.router.call<T>(method, { connectionId: LOCAL, ...args });
  }

  private remote<T = void>(connectionId: string, method: (typeof LINK_CALLS)[number] | 'open_tickets', args: object): Promise<T> {
    return this.router.call<T>(method, { connectionId, ...args });
  }
}

/** The remote doesn't know the call. */
export function olderRemote(e: unknown): boolean {
  return (e as { code?: string })?.code === 'not_found' || text(e).includes('no such method');
}

/** Neither machine has these, so the remote's ticket merges will fail until someone sets them there. */
function identityNote(remote: string, missing: ('name' | 'email')[]): string {
  const set = missing.map((k) => (k === 'name' ? 'git config --global user.name "Your Name"' : 'git config --global user.email "you@example.com"'));
  return `Linked. Git on ${remote} has no ${missing.map((k) => `user.${k}`).join(' or ')}, and neither does this Mac, so tickets can't merge there yet. On ${remote}, run: ${set.join('; ')}`;
}

function text(e: unknown): string {
  return typeof e === 'string' ? e : ((e as { message?: string })?.message ?? String(e));
}

function cached<T>(map: Map<string, T>, key: string, make: () => T): T {
  let v = map.get(key);
  if (!v) map.set(key, (v = make()));
  return v;
}
