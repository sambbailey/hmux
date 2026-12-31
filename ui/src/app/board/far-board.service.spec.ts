import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardDto, HmuxApi, TicketDto } from '../api.service';
import { LinkService } from '../link/link.service';
import { linkState } from '../link/testing';
import { LinkedService } from '../linked.service';
import { FarBoardService } from './far-board.service';

describe('FarBoardService', () => {
  const twin = signal<{ id: string } | null>({ id: 'r1' });
  const offline = signal(false);
  const state = signal<ReturnType<typeof linkState> | null>(null);
  let n: number;
  let changed: (e: { workspaceId: string }) => void;
  let boardState: ReturnType<typeof vi.fn>;

  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      TestBed.tick();
      await new Promise((r) => setTimeout(r));
    }
  };
  async function start() {
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: { boardState, onBoardChanged: async (cb: typeof changed) => ((changed = cb), () => {}) } },
        { provide: LinkedService, useValue: { twin, home: () => ({ id: 'w1' }), machineOf: () => 'devbox', offline: () => offline() } },
        { provide: LinkService, useValue: { state: () => state } },
      ],
    });
    const svc = TestBed.inject(FarBoardService);
    await settle();
    return svc;
  }

  beforeEach(() => {
    twin.set({ id: 'r1' });
    offline.set(false);
    state.set(null);
    n = 0;
    boardState = vi.fn(async () => ({ tickets: [], running: ++n }) as unknown as BoardDto);
  });

  it('loads the twin’s board and reloads on its changes only', async () => {
    const svc = await start();
    expect(boardState).toHaveBeenCalledWith('r1');
    changed({ workspaceId: 'w1' });
    await settle();
    expect(svc.board()?.running).toBe(1);
    changed({ workspaceId: 'r1' });
    await settle();
    expect(svc.board()?.running).toBe(2);
  });

  it('holds the last board while the remote is away, and reloads when it is back', async () => {
    const svc = await start();
    offline.set(true);
    await settle();
    expect(svc.board()?.running).toBe(1);
    expect(boardState).toHaveBeenCalledTimes(1);
    offline.set(false);
    await settle();
    expect(svc.board()?.running).toBe(2);
  });

  it('is empty for a workspace that is not linked', async () => {
    twin.set(null);
    const svc = await start();
    expect(svc.board()).toBeNull();
    expect(svc.twin()).toBeNull();
  });

  it('says which done tickets have not been brought in', async () => {
    const svc = await start();
    const done = (id: number, parentId?: number) => ({ id, parentId, state: 'done' }) as TicketDto;
    expect(svc.unbrought()(done(1))).toBe(true);
    state.set(linkState({ tickets: [{ id: 2, label: 'T-2', title: '', mergeSha: '', additions: 0, deletions: 0 }] }));
    expect([done(1), done(2), done(2, 9)].map(svc.unbrought())).toEqual([false, true, false]);
  });
});
