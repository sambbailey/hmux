import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardDto, HmuxApi } from '../api.service';
import { BoardService } from './board.service';

describe('BoardService', () => {
  it('reopening the same workspace keeps the loaded board on screen while it refetches', async () => {
    const b: BoardDto = { isGit: true, columns: ['Backlog', 'In Progress', 'Review', 'Done'], tickets: [], running: 0, maxConcurrent: 1 };
    const api = {
      boardState: vi.fn(async () => b),
      boardConfigGet: vi.fn(async () => ({ effective: {} })),
      onBoardChanged: vi.fn(async () => () => {}),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(BoardService);
    await svc.open('w1');
    svc.close();
    const again = svc.open('w1');
    expect(svc.board()).toBe(b);
    expect(svc.loadedFor()).toBe('w1');
    await again;
  });

  it('Plan with AI creates the ticket parked so auto-start never takes it', async () => {
    localStorage.clear();
    const api = { ticketCreate: vi.fn(async () => ({ id: 9 })) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(BoardService);
    svc.patchDraft('w1', { title: 'Big idea', epic: false });
    expect(await svc.planInDialog('w1')).toBe(true);
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Big idea', '', '', [], true, 'task');
    expect(svc.draft('w1').planTicket).toBe(9);
  });
});
