import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { Subject } from 'rxjs';
import { vi } from 'vitest';
import { RemoteDto, RemotesService, RemoteStatus } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { OpenTicket, OpenTicketsService } from './open-tickets.service';
import { openTicket } from './testing';

const settle = () => vi.advanceTimersByTimeAsync(150);

describe('OpenTicketsService', () => {
  const status = signal<Record<string, RemoteStatus>>({});
  const remotes = signal<RemoteDto[]>([]);
  let lists: Record<string, () => Promise<OpenTicket[]>>;
  let asked: string[];
  let events: Record<string, () => void>;
  let s: OpenTicketsService;
  let stop: () => void;

  beforeEach(async () => {
    vi.useFakeTimers();
    asked = [];
    events = {};
    lists = { [LOCAL]: async () => [openTicket({ id: 1 })], box: async () => [openTicket({ id: 2 })] };
    remotes.set([{ id: 'box', name: 'build-box', sshHost: 'b', daemonPort: 7777 }]);
    status.set({ box: { state: 'connected' } });
    const router = {
      resync$: new Subject<void>(),
      call: async (_: string, a: { connectionId: string }) => (asked.push(a.connectionId), lists[a.connectionId]()),
      on: async (e: string, cb: () => void) => ((events[e] = cb), () => {}),
    };
    TestBed.configureTestingModule({ providers: [{ provide: RoutingTransport, useValue: router }, { provide: RemotesService, useValue: { remotes, status } }] });
    s = TestBed.inject(OpenTicketsService);
    stop = s.watch();
    TestBed.tick();
    await settle();
  });
  afterEach(() => (stop(), vi.useRealTimers()));
  const ids = () => s.tickets().map((x) => `${x.connection} ${x.t.id}`);

  it('has the tickets of this Mac and of every connected remote', () => {
    expect(ids()).toEqual(['local 1', 'box 2']);
  });

  it('a dropped remote takes its tickets with it', () => {
    status.set({ box: { state: 'reconnecting' } });
    TestBed.tick();
    expect(ids()).toEqual(['local 1']);
  });

  it('an older remote is quiet', async () => {
    const error = vi.spyOn(console, 'error');
    lists['box'] = () => Promise.reject({ code: 'not_found', message: 'no such method: open_tickets' });
    status.set({ box: { state: 'reconnecting' } });
    TestBed.tick();
    status.set({ box: { state: 'connected' } });
    TestBed.tick();
    await settle();
    expect(ids()).toEqual(['local 1']);
    expect(error).not.toHaveBeenCalled();
  });

  it('asks again when a board changes, not whenever a chat moves', async () => {
    asked.length = 0;
    expect(Object.keys(events)).toEqual(['board-changed']);
    events['board-changed']();
    events['board-changed']();
    await settle();
    expect(asked).toEqual([LOCAL, 'box']);
  });

  it('a late answer never replaces a newer one', async () => {
    let land: (l: OpenTicket[]) => void = () => {};
    lists['box'] = () => new Promise((r) => (land = r));
    s.refresh();
    await settle();
    lists['box'] = async () => [openTicket({ id: 3 })];
    s.refresh();
    await settle();
    land([openTicket({ id: 2 })]);
    await settle();
    expect(ids()).toEqual(['local 1', 'box 3']);
  });

  it('stops asking once nobody watches', async () => {
    stop();
    asked.length = 0;
    events['board-changed']();
    s.refresh();
    await settle();
    expect(asked).toEqual([]);
  });
});
