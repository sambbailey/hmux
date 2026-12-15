import { TestBed } from '@angular/core/testing';
import { describe, expect, it, vi } from 'vitest';
import { HmuxApi, type BoardChangedEvent, type BoardDto, type TicketDto, type TicketState } from '../api.service';
import { BoardCountService, activeTicketCount } from './board-count.service';

const t = (state: TicketState, over: Partial<TicketDto> = {}): TicketDto => ({ id: 1, state, proposed: false, parentId: null, ...over }) as TicketDto;
const board = (tickets: TicketDto[]): BoardDto => ({ columns: [], tickets }) as unknown as BoardDto;

function setup(boards: Record<string, BoardDto>) {
  let emit: (e: BoardChangedEvent) => void = () => {};
  const api = {
    boardState: vi.fn(async (ws: string) => boards[ws]),
    onBoardChanged: vi.fn(async (cb: (e: BoardChangedEvent) => void) => {
      emit = cb;
      return () => {};
    }),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const svc = TestBed.inject(BoardCountService);
  const flush = () => new Promise((r) => setTimeout(r, 0));
  return { api, svc, flush, emit: (e: BoardChangedEvent) => emit(e) };
}

describe('activeTicketCount', () => {
  it('counts backlog, in progress, blocked and review; not done, drafts or subtasks', () => {
    expect(
      activeTicketCount([
        t('backlog'), t('in_progress'), t('blocked'), t('review'),
        t('done'), t('backlog', { proposed: true }), t('in_progress', { parentId: 4 }),
      ]),
    ).toBe(4);
  });
});

describe('BoardCountService', () => {
  it("watch loads the project's count; a change for it refetches, a change for another does not", async () => {
    const boards = { w1: board([t('backlog'), t('review')]) };
    const { api, svc, flush, emit } = setup(boards);
    svc.watch('w1');
    await flush();
    expect(svc.count()).toBe(2);
    boards.w1 = board([t('backlog'), t('review'), t('in_progress')]);
    emit({ workspaceId: 'w1' });
    await flush();
    expect(svc.count()).toBe(3);
    emit({ workspaceId: 'w2' });
    await flush();
    expect(api.boardState).toHaveBeenCalledTimes(2);
    expect(api.onBoardChanged).toHaveBeenCalledTimes(1);
  });

  it("a slow fetch for the previous project never overwrites the current one's count", async () => {
    let release!: () => void;
    const { api, svc, flush } = setup({});
    api.boardState.mockImplementation((ws: string) =>
      ws === 'slow'
        ? new Promise<BoardDto>((r) => (release = () => r(board([t('backlog'), t('backlog'), t('backlog')]))))
        : Promise.resolve(board([t('review')])),
    );
    svc.watch('slow');
    svc.watch('fast');
    await flush();
    release();
    await flush();
    expect(svc.count()).toBe(1);
  });

  it('null (the home workspace) clears the count', async () => {
    const { svc, flush } = setup({ w1: board([t('backlog')]) });
    svc.watch('w1');
    await flush();
    svc.watch(null);
    await flush();
    expect(svc.count()).toBe(0);
  });
});
