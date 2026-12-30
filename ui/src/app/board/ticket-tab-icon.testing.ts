import { signal } from '@angular/core';
import { OpenTicketsService, TicketAt } from '../overview/open-tickets.service';
import { BoardDto, TicketDto } from '../api.service';
import { BoardService } from './board.service';

/** What a ticket's icon looks up, for tests: the board loaded for `ws` and the tickets at work. */
export function ticketLookups(over: { ws?: string; board?: TicketDto[]; open?: TicketAt[] } = {}) {
  return [
    { provide: BoardService, useValue: { loadedFor: signal(over.board ? (over.ws ?? 'w') : null), board: signal(over.board ? ({ tickets: over.board } as BoardDto) : null) } },
    { provide: OpenTicketsService, useValue: { tickets: signal(over.open ?? []) } },
  ];
}
