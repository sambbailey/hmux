import { computed, effect, inject, Injectable, signal, untracked } from '@angular/core';
import { BoardDto, HmuxApi, TicketDto } from '../api.service';
import { LinkService } from '../link/link.service';
import { LinkedService } from '../linked.service';

/** The remote's side of the linked pair on screen. */
export interface FarTwin {
  ws: string;
  /** This Mac's workspace of the pair. */
  home: string;
  name: string;
  offline: boolean;
}

/**
 * The twin's ticket board, beside `BoardService`'s: kept fresh while the remote
 * is there, and the last one held while it is away.
 */
@Injectable({ providedIn: 'root' })
export class FarBoardService {
  private readonly api = inject(HmuxApi);
  private readonly linked = inject(LinkedService);
  private readonly links = inject(LinkService);

  readonly twin = computed<FarTwin | null>(
    () => {
      const t = this.linked.twin();
      const home = this.linked.home();
      if (!t || !home) return null;
      return { ws: t.id, home: home.id, name: this.linked.machineOf(t.id) ?? '', offline: this.linked.offline(t.id) };
    },
    { equal: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );

  private readonly boards = signal<Record<string, BoardDto>>({});
  readonly board = computed(() => {
    const t = this.twin();
    return t ? (this.boards()[t.ws] ?? null) : null;
  });

  /** Done there, and its work not on this Mac yet (or not looked at yet). */
  readonly unbrought = computed(() => {
    const t = this.twin();
    const state = t ? this.links.state(t.home)() : null;
    const waiting = state && new Set(state.tickets.map((x) => x.id));
    return (ticket: TicketDto) => !!t && ticket.state === 'done' && !ticket.parentId && (!waiting || waiting.has(ticket.id));
  });

  private seq = 0;

  constructor() {
    const load = computed(() => {
      const t = this.twin();
      return t && !t.offline ? t.ws : null;
    });
    effect(() => {
      if (load()) untracked(() => void this.refetch());
    });
    void this.api.onBoardChanged((e) => {
      if (e.workspaceId === load()) void this.refetch();
    });
  }

  async refetch(): Promise<void> {
    const t = this.twin();
    if (!t || t.offline) return;
    const seq = ++this.seq;
    try {
      const board = await this.api.boardState(t.ws);
      if (seq === this.seq) this.boards.update((all) => ({ ...all, [t.ws]: board }));
    } catch {
      // Keep the last board: a failed fetch is not an empty one.
    }
  }
}
