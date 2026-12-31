import { BoardDto, TicketDto } from '../api.service';

/** A ticket on the joined board of a linked pair: whose it is, and whether that machine is away. */
export interface Card {
  /** Unique over both boards: each numbers its own tickets. */
  key: string;
  ws: string;
  /** The remote's. */
  far: boolean;
  away: boolean;
  t: TicketDto;
}

export interface Far {
  ws: string;
  board: BoardDto | null;
  offline: boolean;
}

export const cardKey = (ws: string, id: number): string => `${ws}:${id}`;

/** This Mac's tickets, then the remote's, each in its own order. */
export function cardsOf(ws: string, board: BoardDto | null, far: Far | null): Card[] {
  const here = board?.tickets ?? [];
  const there = far?.board?.tickets ?? [];
  // A ticket on its way is on both until the move ends: one copy shows. Mostly the
  // leaving one; while the remote is away, this Mac's, the one Keep it here can release.
  const pair = (a: TicketDto, b: TicketDto) => !!a.moving && !!b.moving && a.moving.out !== b.moving.out && a.title === b.title;
  const away = !!far?.offline;
  const hidden = (t: TicketDto, other: TicketDto[], mine: boolean) =>
    other.some((o) => pair(t, o)) && (away ? !mine : !t.moving!.out);
  return [
    ...here.filter((t) => !hidden(t, there, true)).map((t) => ({ key: cardKey(ws, t.id), ws, far: false, away: false, t })),
    ...there.filter((t) => !hidden(t, here, false)).map((t) => ({ key: cardKey(far!.ws, t.id), ws: far!.ws, far: true, away, t })),
  ];
}

/** "2 of 4 running", over both machines; an offline remote does not count. */
export function countOf(board: BoardDto | null, far: Far | null): { running: number; max: number } {
  const both = [board, far && !far.offline ? far.board : null];
  return {
    running: both.reduce((n, b) => n + (b?.running ?? 0), 0),
    max: both.reduce((n, b) => n + (b?.maxConcurrent ?? 0), 0),
  };
}
