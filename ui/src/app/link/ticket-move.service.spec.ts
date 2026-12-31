import { computed, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { UnlinkedPairDto, WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';
import { MoveRow, TicketMoveService } from './ticket-move.service';

/** A machine's board as the backend keeps it (see `tickets/moves.rs`). */
class Machine {
  tickets = new Map<number, string>();
  rows: MoveRow[] = [];
  next = 1;
  older = false;
  /** Screenshots a ticket carries. */
  shots = 1;
  private keys = 0;

  add(title: string): number {
    this.tickets.set(this.next, title);
    return this.next++;
  }

  held(id: number): boolean {
    return this.rows.some((r) => r.status === 'held' && r.ticketId === id);
  }

  run(method: string, a: Record<string, any>): unknown {
    if (this.older) throw { code: 'not_found' };
    const row = (key: string, dir: string) => this.rows.find((r) => r.key === key && r.dir === dir);
    switch (method) {
      case 'ticket_move_out': {
        const key = `k${++this.keys}-${a['machine']}`;
        this.rows.push({ key, dir: 'out', status: 'held', machine: a['machine'], ticketId: a['id'] });
        const shots = Array.from({ length: this.shots }, (_, i) => ({ n: i + 1, name: 'a.png' }));
        return { key, tickets: [{ title: this.tickets.get(a['id']), shots }] };
      }
      case 'ticket_move_file':
        if (row(a['key'], 'out')?.status !== 'held') throw 'this move is over';
        return { name: 'a.png', data: '' };
      case 'ticket_move_put':
        return null;
      case 'ticket_move_in': {
        const key = a['package'].key;
        const old = row(key, 'in');
        if (old?.status === 'refused') throw 'this move was taken back';
        if (old) return old.ticketId;
        const id = this.add(a['package'].tickets[0].title);
        this.rows.push({ key, dir: 'in', status: 'held', machine: a['machine'], ticketId: id });
        return id;
      }
      case 'ticket_move_end': {
        const { key, end } = a;
        let r = row(key, end === 'remove' || (end === 'keep' && row(key, 'out')?.status === 'held') ? 'out' : 'in') ?? row(key, 'out');
        if (!r && end === 'refuse') {
          r = { key, dir: 'in', status: 'refused', machine: '', ticketId: null };
          this.rows.push(r);
        }
        if (!r) throw 'no such move';
        if (r.status === 'held') {
          if (end === 'remove' && r.dir === 'out') {
            this.tickets.delete(r.ticketId!);
            r.status = 'moved';
          } else if (end === 'keep') r.status = r.dir === 'out' ? 'kept' : 'settled';
          else if (end === 'settle' && r.dir === 'in') r.status = 'settled';
          else if (end === 'drop' && r.dir === 'in') {
            this.tickets.delete(r.ticketId!);
            r.status = 'refused';
          }
        }
        return { ...r };
      }
      case 'ticket_moves':
        return this.rows.map((r) => ({ ...r }));
      case 'board_numbers':
        this.next = Math.max(this.next, a['atLeast'] ?? 0);
        return this.next;
    }
    throw new Error(method);
  }
}

const link: WorkspaceLinkDto = { remoteId: 'box', remoteName: 'devbox', remoteWorkspaceId: 'r1', remotePath: '/p', autoBringIn: false, pushAfter: false, numbered: true };

describe('TicketMoveService', () => {
  const online = signal(true);
  const workspaces = signal<WorkspaceDto[]>([]);
  let mac: Machine;
  let box: Machine;
  let calls: string[];
  /** Cut the connection at the nth call that changes something, before or after it takes effect. */
  let cut: { at: number; after: boolean } | null;
  let writes: number;
  /** Run `f` just before the nth call from when it was armed, reads included. */
  let before: { n: number; f: () => void } | null;
  let counted: number;
  let options: ReturnType<typeof vi.fn>;
  let forget: ReturnType<typeof vi.fn>;
  let svc: TicketMoveService;

  const ws = (over: Partial<WorkspaceLinkDto> = {}): WorkspaceDto => ({ id: 'w1', name: 'app', path: '/a', agents: [], groups: [], link: { ...link, ...over } });
  const settle = async () => {
    for (let i = 0; i < 6; i++) {
      TestBed.tick();
      await new Promise((r) => setTimeout(r));
    }
  };

  async function start(): Promise<void> {
    TestBed.configureTestingModule({
      providers: [
        {
          provide: RoutingTransport,
          useValue: {
            call: async (method: string, a: Record<string, unknown>) => {
              if (before && ++counted === before.n) {
                const f = before.f;
                before = null;
                f();
              }
              const remote = a['connectionId'] === 'box';
              if (remote && !online()) throw 'unknown connection';
              calls.push(`${remote ? 'box' : 'mac'} ${method}`);
              const m = remote ? box : mac;
              const changes = method !== 'ticket_moves' && method !== 'ticket_move_file';
              const here = changes && cut && ++writes === cut.at;
              if (here && !cut!.after) {
                online.set(false);
                throw 'dropped';
              }
              const out = m.run(method, a);
              if (here) {
                online.set(false);
                throw 'answer lost';
              }
              return out;
            },
          },
        },
        {
          provide: LinkService,
          useValue: {
            // As the real service: only a workspace still linked is online.
            online: (id: string) => computed(() => online() && !!workspaces().find((w) => w.id === id)?.link),
            options,
            forget,
            connected: computed(() => (online() ? ['box'] : [])),
          },
        },
        { provide: WorkspaceStore, useValue: { workspaces } },
      ],
    });
    svc = TestBed.inject(TicketMoveService);
    await settle();
  }

  beforeEach(() => {
    online.set(true);
    workspaces.set([ws()]);
    mac = new Machine();
    box = new Machine();
    box.next = 1000;
    calls = [];
    cut = null;
    writes = 0;
    before = null;
    counted = 0;
    options = vi.fn(async () => {});
    forget = vi.fn(async (id: string, pair: UnlinkedPairDto) => {
      workspaces.update((all) =>
        all.map((w) => (w.id === id ? { ...w, unlinked: (w.unlinked ?? []).filter((p) => JSON.stringify(p) !== JSON.stringify(pair)) } : w)),
      );
    });
  });

  const pair: UnlinkedPairDto = { remoteId: 'box', remoteName: 'devbox', remoteWorkspaceId: 'r1' };
  /** What `link_remove` does on the Mac: its held rows let go, the link goes and the pair is remembered. */
  function unlinkAway(): void {
    letGo();
    hear();
  }
  /** `keep_all` on the Mac. */
  function letGo(): void {
    for (const r of mac.rows) if (r.status === 'held') r.status = r.dir === 'out' ? 'kept' : 'settled';
  }
  /** The page hears of the unlink. */
  function hear(): void {
    workspaces.set([{ ...ws(), link: undefined, unlinked: [pair] }]);
  }
  /** Unlink just before the nth call from now; the page hears of it then too, or not yet. */
  function unlinkBefore(n: number, heard = true): void {
    counted = 0;
    before = { n, f: heard ? unlinkAway : letGo };
  }
  const left = () => [mac, box].flatMap((m) => [...m.tickets.keys()].map((t) => ({ title: m.tickets.get(t), held: m.held(t) })));
  /** Cut a move of a new ticket at write `at`; the remote is away afterwards. */
  async function cutMove(back: boolean, at: number, after: boolean): Promise<void> {
    const source = back ? box : mac;
    const id = source.add('Ship it');
    await start();
    cut = { at, after };
    writes = 0;
    await svc.move(back ? 'r1' : 'w1', id, back ? 'w1' : 'r1').catch(() => {});
    cut = null;
    await settle();
  }

  it('moves a ticket: held, carried, created, removed, released', async () => {
    const id = mac.add('Ship it');
    await start();
    calls = [];
    const got = await svc.move('w1', id, 'r1');
    expect(got).toEqual({ workspaceId: 'r1', id: 1000 });
    expect(calls).toEqual([
      'mac ticket_move_out', 'mac ticket_move_file', 'box ticket_move_put', 'box ticket_move_in', 'mac ticket_move_end', 'box ticket_move_end',
    ]);
    expect([mac.tickets.size, box.tickets.get(1000), box.held(1000)]).toEqual([0, 'Ship it', false]);
  });

  // out, put, in, end remove, end settle
  for (const back of [false, true]) {
    for (let at = 1; at <= 5; at++) {
      for (const after of [false, true]) {
        it(`${back ? 'back' : 'there'}: cut ${after ? 'after' : 'before'} write ${at} leaves one ticket, not held`, async () => {
          const source = back ? box : mac;
          const id = source.add('Ship it');
          await start();
          cut = { at, after };
          writes = 0;
          await svc.move(back ? 'r1' : 'w1', id, back ? 'w1' : 'r1').catch(() => {});
          cut = null;
          await settle();
          online.set(true);
          await settle();
          const left = [mac, box].flatMap((m) => [...m.tickets.keys()].map((t) => ({ title: m.tickets.get(t), held: m.held(t) })));
          expect(left).toEqual([{ title: 'Ship it', held: false }]);
        });
      }
    }
  }

  for (const back of [false, true]) {
    for (let at = 1; at <= 5; at++) {
      for (const after of [false, true]) {
        it(`${back ? 'back' : 'there'}: unlinked away, cut ${after ? 'after' : 'before'} write ${at}, finishes on reconnect`, async () => {
          await cutMove(back, at, after);
          expect(online()).toBe(false);
          unlinkAway();
          await settle();
          online.set(true);
          await settle();
          expect(left()).toEqual([{ title: 'Ship it', held: false }]);
          expect(forget).toHaveBeenCalledExactlyOnceWith('w1', pair);
          expect(workspaces()[0].unlinked).toEqual([]);
        });
      }
    }
    for (const at of [1, 2]) {
      for (const after of [false, true]) {
        it(`${back ? 'back' : 'there'}: a finish cut ${after ? 'after' : 'before'} its write ${at} ends at the next connection`, async () => {
          await cutMove(back, 3, true);
          unlinkAway();
          await settle();
          cut = { at, after };
          writes = 0;
          online.set(true);
          await settle();
          cut = null;
          online.set(true);
          await settle();
          expect(left()).toEqual([{ title: 'Ship it', held: false }]);
          expect(forget).toHaveBeenCalledOnce();
        });
      }
    }
  }

  // out, (file, put) per screenshot, in, end remove, end settle
  for (const back of [false, true]) {
    for (const shots of [0, 1]) {
      const calls = shots ? 6 : 4;
      for (let n = 1; n <= calls; n++) {
        for (const heard of [true, false]) {
          const what = `${back ? 'back' : 'there'}, ${shots} screenshot(s): unlinked before call ${n}, heard ${heard ? 'at once' : 'after the move'}`;
          it(`${what}, leaves one ticket`, async () => {
            const source = back ? box : mac;
            source.shots = shots;
            const id = source.add('Ship it');
            await start();
            unlinkBefore(n, heard);
            const got = await svc.move(back ? 'r1' : 'w1', id, back ? 'w1' : 'r1').then(
              (v) => ({ v }),
              (e: Error) => ({ e: e.message }),
            );
            if (!heard) hear();
            await settle();
            expect(left()).toEqual([{ title: 'Ship it', held: false }]);
            const onMac = back || (n >= 2 && n <= calls - 1);
            expect([mac.tickets.size, box.tickets.size]).toEqual(onMac ? [1, 0] : [0, 1]);
            expect(forget).toHaveBeenCalledOnce();
            if (heard) {
              if (onMac && !back) expect(got).toEqual({ e: 'Unlinked while moving. The ticket stays on this Mac.' });
              else expect(got).toEqual({ v: { workspaceId: back ? 'w1' : 'r1', id: [...(back ? mac : box).tickets.keys()][0] } });
            }
          });
        }
      }
    }
  }

  // ticket_moves on both, refuse, end remove, end settle
  for (let n = 1; n <= 5; n++) {
    it(`unlinked before call ${n} of a reconnect finishing a cut move: one ticket`, async () => {
      await cutMove(false, 3, true);
      unlinkBefore(n);
      online.set(true);
      await settle();
      expect(left()).toEqual([{ title: 'Ship it', held: false }]);
      expect([mac.tickets.size, box.tickets.size]).toEqual(n <= 4 ? [1, 0] : [0, 1]);
    });
  }

  it('a move waiting its turn when the workspace is unlinked does not start', async () => {
    const a = mac.add('Ship it');
    const b = mac.add('Ship that');
    await start();
    calls = [];
    unlinkBefore(2);
    const first = svc.move('w1', a, 'r1');
    const second = svc.move('w1', b, 'r1');
    await expect(first).rejects.toThrow('Unlinked while moving. The ticket stays on this Mac.');
    await expect(second).rejects.toThrow('This workspace is not linked.');
    await settle();
    expect([...mac.tickets.values()]).toEqual(['Ship it', 'Ship that']);
    expect(box.tickets.size).toBe(0);
    expect(calls.filter((c) => c.endsWith('ticket_move_out')).length).toBe(1);
  });

  it('leaves a held copy the Mac knows nothing about, and remembers the pair', async () => {
    const id = box.add('From elsewhere');
    box.rows.push({ key: 'k1-third', dir: 'in', status: 'held', machine: 'third', ticketId: id });
    workspaces.set([{ ...ws(), link: undefined, unlinked: [pair] }]);
    await start();
    expect(box.held(id)).toBe(true);
    expect(forget).not.toHaveBeenCalled();
  });

  it('never touches the Mac’s held rows of a newer link', async () => {
    const id = mac.add('Going elsewhere');
    mac.rows.push({ key: 'k1-other', dir: 'out', status: 'held', machine: 'other', ticketId: id });
    workspaces.set([{ ...ws(), link: undefined, unlinked: [pair] }]);
    await start();
    expect(mac.held(id)).toBe(true);
    expect(forget).toHaveBeenCalledOnce();
  });

  it('an older remote unlinked earlier: nothing thrown, the pair stays', async () => {
    box.older = true;
    workspaces.set([{ ...ws(), link: undefined, unlinked: [pair] }]);
    await start();
    expect(forget).not.toHaveBeenCalled();
  });

  it('unlinking while the remote is connected finishes at once', async () => {
    const id = mac.add('Ship it');
    const pkg = mac.run('ticket_move_out', { id, machine: 'devbox' }) as { key: string; tickets: unknown[] };
    box.run('ticket_move_in', { machine: 'This Mac', package: pkg });
    workspaces.set([{ ...ws(), link: undefined }]);
    await start();
    unlinkAway();
    await settle();
    expect(left()).toEqual([{ title: 'Ship it', held: false }]);
    expect([mac.tickets.size, box.tickets.size]).toEqual([1, 0]);
    expect(forget).toHaveBeenCalledOnce();
  });

  it('says a cut-off move finishes later', async () => {
    const id = mac.add('Ship it');
    await start();
    cut = { at: 3, after: true };
    writes = 0;
    await expect(svc.move('w1', id, 'r1')).rejects.toThrow('Moving to devbox. It finishes when devbox is back.');
  });

  it('a move and a settle of one workspace never overlap', async () => {
    const id = mac.add('Ship it');
    await start();
    calls = [];
    const move = svc.move('w1', id, 'r1');
    const after = svc.settle('w1');
    await Promise.all([move, after]);
    expect(calls.slice(-2)).toEqual(['mac ticket_moves', 'box ticket_moves']);
    expect(calls.indexOf('mac ticket_moves')).toBe(6);
  });

  it('Keep it here releases it while the other machine is away', async () => {
    const id = mac.add('Ship it');
    await start();
    cut = { at: 3, after: true };
    writes = 0;
    await svc.move('w1', id, 'r1').catch(() => {});
    cut = null;
    await svc.keep('w1', id);
    expect(mac.held(id)).toBe(false);
    await settle();
    online.set(true);
    await settle();
    expect([mac.tickets.size, box.tickets.size]).toEqual([1, 0]);
  });

  it('an older remote cannot move tickets, and nothing is thrown on connect', async () => {
    box.older = true;
    workspaces.set([ws({ numbered: false })]);
    await start();
    expect(svc.blocked('w1')()).toBe('older');
    expect(options).not.toHaveBeenCalled();
    online.set(false);
    expect(svc.blocked('w1')()).toBe('offline');
  });

  for (const [a, b, want] of [[48, 13, 1000], [1000, 7, 2000], [13, 1000, 1000]]) {
    it(`numbers ${a} and ${b} leave the remote at ${want}, once`, async () => {
      mac.next = a;
      box.next = b;
      workspaces.set([ws({ numbered: false })]);
      await start();
      expect([mac.next, box.next]).toEqual([a, want]);
      expect(options).toHaveBeenCalledExactlyOnceWith('w1', { numbered: true });
      expect(calls.filter((c) => c === 'box board_numbers').length).toBe(want === b ? 1 : 2);
    });
  }

  it('uses This Mac’s own connection for this Mac', async () => {
    await start();
    expect(LOCAL).toBeTruthy();
    expect(calls[0]).toBe('mac ticket_moves');
  });
});
