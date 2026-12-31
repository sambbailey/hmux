import { computed, effect, inject, Injectable, Signal, signal, untracked } from '@angular/core';
import { UnlinkedPairDto, WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService, olderRemote } from './link.service';

/** The calls a move makes, to this Mac's server and to the remote's. */
export const MOVE_CALLS = ['ticket_move_out', 'ticket_move_file', 'ticket_move_put', 'ticket_move_in', 'ticket_move_end', 'ticket_moves', 'board_numbers'] as const;

const UNLINKED = 'Unlinked while moving. The ticket stays on this Mac.';

export type MoveEnd = 'remove' | 'keep' | 'settle' | 'drop' | 'refuse';

export interface MoveRow {
  key: string;
  dir: 'out' | 'in';
  status: 'held' | 'moved' | 'kept' | 'settled' | 'refused';
  machine: string;
  ticketId: number | null;
}

interface MovePackage {
  key: string;
  tickets: { shots?: { n: number; name: string }[] }[];
}

interface Side {
  conn: string;
  ws: string;
  name: string;
}

interface Linked {
  id: string;
  link: WorkspaceLinkDto;
}

interface Unlinked {
  home: string;
  pair: UnlinkedPairDto;
}

/**
 * Moves a ticket that has not started between the two machines of a linked
 * workspace: held here, created there, removed here, released there. A move cut
 * off part way is finished or taken back at the next connection. Also makes the
 * remote's ticket numbers jump past this Mac's, once per link. After an unlink
 * the Mac finishes the remote's side of a cut-off move when that remote next
 * connects, by the Mac's own move rows, then forgets the pair.
 */
@Injectable({ providedIn: 'root' })
export class TicketMoveService {
  private readonly router = inject(RoutingTransport);
  private readonly links = inject(LinkService);
  private readonly store = inject(WorkspaceStore);

  private readonly older = signal<ReadonlySet<string>>(new Set<string>());
  private readonly queues = new Map<string, Promise<unknown>>();
  private readonly views = new Map<string, Signal<'' | 'offline' | 'older'>>();

  private readonly linked = computed<Linked[]>(
    () => this.store.workspaces().filter((w): w is WorkspaceDto & { link: WorkspaceLinkDto } => !w.connectionId && !!w.link).map((w) => ({ id: w.id, link: w.link })),
    { equal: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );

  private readonly unlinked = computed<Unlinked[]>(
    () => this.store.workspaces().flatMap((w) => (w.connectionId ? [] : (w.unlinked ?? []).map((pair) => ({ home: w.id, pair })))),
    { equal: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );

  constructor() {
    let up = new Set<string>();
    effect(() => {
      const now = new Set(this.linked().filter((l) => this.links.online(l.id)()).map((l) => `${l.id} ${l.link.remoteWorkspaceId}`));
      untracked(() => {
        for (const key of now) if (!up.has(key)) void this.arrive(key.split(' ')[0]);
        up = now;
      });
    });
    let back = new Set<string>();
    effect(() => {
      const connected = this.links.connected();
      const here = this.unlinked().filter((u) => connected.includes(u.pair.remoteId));
      const now = new Map(here.map((u) => [JSON.stringify(u), u]));
      untracked(() => {
        for (const [key, u] of now) if (!back.has(key)) void this.finish(u.home, u.pair);
        back = new Set(now.keys());
      });
    });
  }

  /** Why nothing can move to or from the remote just now. */
  blocked(home: string): Signal<'' | 'offline' | 'older'> {
    let v = this.views.get(home);
    if (!v) this.views.set(home, (v = computed(() => (!this.links.online(home)() ? 'offline' : this.older().has(home) ? 'older' : ''))));
    return v;
  }

  /** Move ticket `id` of workspace `from` to `to`, the other side of the pair. */
  move(from: string, id: number, to: string): Promise<{ workspaceId: string; id: number }> {
    const pair = this.linked().find((l) => [l.id, l.link.remoteWorkspaceId].includes(from));
    if (!pair) return Promise.reject(new Error('This workspace is not linked.'));
    const home = pair.id;
    return this.queued(home, async () => {
      // Unlinked while this move waited its turn.
      if (!this.stillLinked(pair)) throw new Error('This workspace is not linked.');
      const [mac, far] = this.sides(pair);
      const [source, target] = from === mac.ws ? [mac, far] : [far, mac];
      let key: string | null = null;
      try {
        const pkg = await this.call<MovePackage>(source, 'ticket_move_out', { id, machine: target.name });
        key = pkg.key;
        for (const shot of pkg.tickets.flatMap((t) => t.shots ?? [])) {
          const file = await this.call(source, 'ticket_move_file', { key, n: shot.n });
          await this.call(target, 'ticket_move_put', { key, n: shot.n, file });
        }
        const there = await this.call<number>(target, 'ticket_move_in', { machine: source.name, package: pkg });
        if ((await this.handOver(source, target, key)).status !== 'kept') return { workspaceId: to, id: there };
      } catch (e) {
        if (olderRemote(e)) {
          this.markOlder(home);
          await this.settleNow(pair).catch(() => {});
          throw new Error(`Update hmux on ${far.name} to move tickets.`);
        }
        if (key && source === mac && !this.stillLinked(pair)) {
          const out = await this.rows(mac).then(
            (rows) => rows.find((r) => r.key === key && r.dir === 'out'),
            () => undefined,
          );
          if (out?.status === 'kept') throw new Error(UNLINKED);
        }
        if (this.links.online(home)()) {
          try {
            await this.settleNow(pair);
            const row = key && (await this.rows(target)).find((r) => r.key === key && r.dir === 'in' && r.status === 'settled');
            if (row && row.ticketId !== null) return { workspaceId: to, id: row.ticketId };
          } catch {
            /* the next connection settles it */
          }
        }
        if (!this.links.online(home)()) throw new Error(`Moving to ${target.name}. It finishes when ${far.name} is back.`);
        throw new Error(text(e));
      }
      // Outside the try, so the catch does not reword it. Only an unlink on
      // this Mac lets go of a held ticket while its remote is connected.
      throw new Error(source === mac ? UNLINKED : `Unlinked while moving. The ticket stays on ${source.name}.`);
    });
  }

  /** Finish or take back whatever was cut off. */
  settle(home: string): Promise<void> {
    const pair = this.linked().find((l) => l.id === home);
    return pair ? this.queued(home, () => this.settleNow(pair)) : Promise.resolve();
  }

  /** Release the held ticket on its own machine while the other is away. */
  keep(ws: string, id: number): Promise<void> {
    const pair = this.linked().find((l) => [l.id, l.link.remoteWorkspaceId].includes(ws));
    if (!pair) return Promise.resolve();
    const [mac, far] = this.sides(pair);
    const side = ws === mac.ws ? mac : far;
    return this.queued(pair.id, async () => {
      const row = (await this.rows(side)).find((r) => r.status === 'held' && r.ticketId === id);
      if (row) await this.end(side, row.key, 'keep');
    });
  }

  /** The remote is here: settle, then number, once per link. */
  private async arrive(home: string): Promise<void> {
    const pair = this.linked().find((l) => l.id === home);
    if (!pair) return;
    try {
      await this.queued(home, async () => {
        this.older.update((s) => new Set([...s].filter((x) => x !== home)));
        await this.settleNow(pair);
        if (!pair.link.numbered && !this.older().has(home)) await this.number(pair);
      });
    } catch (e) {
      if (olderRemote(e)) this.markOlder(home);
      // Anything else is tried again at the next connection.
    }
  }

  private async settleNow(pair: Linked): Promise<void> {
    const [mac, far] = this.sides(pair);
    let rows: MoveRow[][];
    try {
      rows = await Promise.all([this.rows(mac), this.rows(far)]);
    } catch (e) {
      if (!olderRemote(e)) throw e;
      this.markOlder(pair.id);
      return;
    }
    for (const [x, y, mine, theirs] of [[mac, far, rows[0], rows[1]], [far, mac, rows[1], rows[0]]] as const) {
      for (const m of mine) {
        if (m.status !== 'held') continue;
        if (m.dir === 'out') {
          // Refused first, so a late arrival can't follow our keeping it.
          if ((await this.end(y, m.key, 'refuse')).status === 'refused') await this.end(x, m.key, 'keep');
          else await this.handOver(x, y, m.key);
        } else {
          const out = theirs.find((r) => r.key === m.key && r.dir === 'out');
          if (!out || out.status === 'moved') await this.end(x, m.key, 'settle');
          else if (out.status === 'kept') await this.end(x, m.key, 'drop');
        }
      }
    }
  }

  /**
   * Finish what an unlink cut off on the remote. Only the remote's held rows
   * are ended: the Mac's own may belong to a newer link. Errors, an older
   * remote's included, wait for the next connection.
   */
  private finish(home: string, pair: UnlinkedPairDto): Promise<void> {
    const mac: Side = { conn: LOCAL, ws: home, name: 'This Mac' };
    const far: Side = { conn: pair.remoteId, ws: pair.remoteWorkspaceId, name: pair.remoteName };
    return this.queued(home, async () => {
      const [mine, theirs] = await Promise.all([this.rows(mac), this.rows(far)]);
      let left = false;
      for (const m of theirs) {
        if (m.status !== 'held') continue;
        if (m.dir === 'out') {
          // Refused first, so a late arrival can't follow our keeping it.
          const here = await this.end(mac, m.key, 'refuse');
          await this.end(far, m.key, here.status === 'refused' ? 'keep' : 'remove');
        } else {
          const out = mine.find((r) => r.key === m.key && r.dir === 'out');
          if (out?.status === 'moved') await this.end(far, m.key, 'settle');
          else if (out?.status === 'kept') await this.end(far, m.key, 'drop');
          else left = true;
        }
      }
      if (!left) await this.links.forget(home, pair);
    }).catch(() => {});
  }

  /** The remote's counter jumps to the next round thousand above both boards. */
  private async number(pair: Linked): Promise<void> {
    const [mac, far] = this.sides(pair);
    const a = await this.call<number>(mac, 'board_numbers', {});
    const b = await this.call<number>(far, 'board_numbers', {});
    if (!(b % 1000 === 0 && b > a)) await this.call(far, 'board_numbers', { atLeast: (Math.floor(Math.max(a, b) / 1000) + 1) * 1000 });
    await this.links.options(pair.id, { numbered: true });
  }

  /**
   * The ticket has arrived on `target`: take it off `source`, then release or
   * drop the target's copy by what the source answers. An unlink may have
   * released the source meanwhile (`kept`); its copy then stays and the
   * target's goes. Returns the source's row.
   */
  private async handOver(source: Side, target: Side, key: string): Promise<MoveRow> {
    const row = await this.end(source, key, 'remove');
    await this.end(target, key, row.status === 'kept' ? 'drop' : 'settle');
    return row;
  }

  /** `pair` is still this Mac's link: not unlinked, nor linked again elsewhere. */
  private stillLinked(pair: Linked): boolean {
    return this.linked().some((l) => l.id === pair.id && l.link.remoteId === pair.link.remoteId && l.link.remoteWorkspaceId === pair.link.remoteWorkspaceId);
  }

  private sides(pair: Linked): [Side, Side] {
    return [
      { conn: LOCAL, ws: pair.id, name: 'This Mac' },
      { conn: pair.link.remoteId, ws: pair.link.remoteWorkspaceId, name: pair.link.remoteName },
    ];
  }

  private rows(side: Side): Promise<MoveRow[]> {
    return this.call<MoveRow[]>(side, 'ticket_moves', {});
  }

  private end(side: Side, key: string, end: MoveEnd): Promise<MoveRow> {
    return this.call<MoveRow>(side, 'ticket_move_end', { key, end });
  }

  private call<T = unknown>(side: Side, method: (typeof MOVE_CALLS)[number], args: object): Promise<T> {
    return this.router.call<T>(method, { connectionId: side.conn, workspaceId: side.ws, ...args });
  }

  private markOlder(home: string): void {
    this.older.update((s) => new Set([...s, home]));
  }

  /** One thing at a time per workspace: a move and a settle never overlap. */
  private queued<T>(home: string, f: () => Promise<T>): Promise<T> {
    const run = (this.queues.get(home) ?? Promise.resolve()).then(f, f);
    this.queues.set(home, run.catch(() => {}));
    return run;
  }
}

function text(e: unknown): string {
  return typeof e === 'string' ? e : ((e as { message?: string })?.message ?? String(e));
}
