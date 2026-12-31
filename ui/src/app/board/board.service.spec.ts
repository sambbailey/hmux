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
    expect(svc.draft('wOld')).toEqual({ title: 'T', description: 'd', acceptance: '', screenshots: ['/a.png'] });
  });

  it('a draft from the old ⌘K box loads with the missing fields empty', () => {
    localStorage.setItem('hmux.boardDraft.wBox', JSON.stringify({ description: 'd' }));
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
    expect(TestBed.inject(BoardService).draft('wBox')).toEqual({ title: '', description: 'd', acceptance: '', screenshots: [] });
  });

  it('a draft holding only a title or done-when text is kept in storage', () => {
    vi.useFakeTimers();
    try {
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
      const svc = TestBed.inject(BoardService);
      svc.patchDraft('wT', { title: 'T' });
      svc.patchDraft('wA', { acceptance: 'a' });
      vi.advanceTimersByTime(1000);
      expect(JSON.parse(localStorage.getItem('hmux.boardDraft.wT')!).title).toBe('T');
      expect(JSON.parse(localStorage.getItem('hmux.boardDraft.wA')!).acceptance).toBe('a');
    } finally {
      vi.useRealTimers();
    }
  });

  it('an action can name another workspace, the linked pair’s', async () => {
    const api = { ticketApprove: vi.fn(async () => {}) };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    await TestBed.inject(BoardService).approve(7, 'r1');
    expect(api.ticketApprove).toHaveBeenCalledWith('r1', 7);
  });

});
