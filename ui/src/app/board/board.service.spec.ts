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

  it('old_draft_with_planTicket_loads', () => {
    localStorage.setItem('hmux.boardDraft.wOld', JSON.stringify({ open: true, title: 'T', description: 'd', planTicket: 4, mode: 'manual', screenshots: ['/a.png'] }));
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
    const svc = TestBed.inject(BoardService);
    expect(svc.draft('wOld')).toEqual({ description: 'd', screenshots: ['/a.png'] });
  });
});
