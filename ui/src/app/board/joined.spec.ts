import { BoardDto, TicketDto } from '../api.service';
import { cardsOf, countOf } from './joined';

const t = (id: number, over: Partial<TicketDto> = {}) => ({ id, title: `t${id}`, ...over }) as TicketDto;
const board = (tickets: TicketDto[], running = 0, maxConcurrent = 2) => ({ tickets, running, maxConcurrent }) as BoardDto;

describe('joined boards', () => {
  it('T-12 on both machines is two cards', () => {
    const cards = cardsOf('w1', board([t(12)]), { ws: 'r1', board: board([t(12)]), offline: false });
    expect(cards.map((c) => [c.key, c.far, c.away])).toEqual([['w1:12', false, false], ['r1:12', true, false]]);
  });

  it('marks an offline remote’s cards away, and leaves them out of the count', () => {
    const far = { ws: 'r1', board: board([t(1)], 1), offline: true };
    expect(cardsOf('w1', null, far)[0].away).toBe(true);
    expect(countOf(board([], 1), far)).toEqual({ running: 1, max: 2 });
    expect(countOf(board([], 1), { ...far, offline: false })).toEqual({ running: 2, max: 4 });
    expect(countOf(board([], 1), null)).toEqual({ running: 1, max: 2 });
  });

  it('a ticket on its way shows once', () => {
    const out = t(3, { title: 'Move me', moving: { machine: 'devbox', out: true } });
    const inn = t(1001, { title: 'Move me', moving: { machine: 'This Mac', out: false } });
    const far = { ws: 'r1', board: board([inn]), offline: false };
    expect(cardsOf('w1', board([out]), far).map((c) => c.key)).toEqual(['w1:3']);
    expect(cardsOf('w1', board([]), far).map((c) => c.key)).toEqual(['r1:1001']);
  });

  it('while the remote is away, the copy that can be kept here is the one shown', () => {
    const out = t(3, { title: 'Move me', moving: { machine: 'This Mac', out: true } });
    const inn = t(1001, { title: 'Move me', moving: { machine: 'devbox', out: false } });
    const far = { ws: 'r1', board: board([out]), offline: true };
    expect(cardsOf('w1', board([inn]), far).map((c) => c.key)).toEqual(['w1:1001']);
    expect(cardsOf('w1', board([inn]), { ...far, offline: false }).map((c) => c.key)).toEqual(['r1:3']);
  });

  it('an unlinked board is its own tickets', () => {
    expect(cardsOf('w1', board([t(1), t(2)]), null).map((c) => c.key)).toEqual(['w1:1', 'w1:2']);
  });
});
