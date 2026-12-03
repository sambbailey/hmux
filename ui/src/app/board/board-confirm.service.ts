import { Injectable, Signal, computed, inject, signal } from '@angular/core';
import { BoardConfirmDto, HmuxApi } from '../api.service';

/**
 * Claude chat tabs' board actions waiting for the owner's Allow. Fetched once
 * on first use, then kept current by `board-confirms` (which always carries
 * the full list).
 */
@Injectable({ providedIn: 'root' })
export class BoardConfirmService {
  private readonly api = inject(HmuxApi);
  readonly all = signal<BoardConfirmDto[]>([]);
  private started = false;
  private readonly byAgent = new Map<string, Signal<BoardConfirmDto[]>>();

  /** `agentId`'s pending confirms, oldest first. */
  forAgent(agentId: string): Signal<BoardConfirmDto[]> {
    this.init();
    let s = this.byAgent.get(agentId);
    if (!s) {
      s = computed(() => this.all().filter((c) => c.agentId === agentId).sort((a, b) => a.id - b.id));
      this.byAgent.set(agentId, s);
    }
    return s;
  }

  /** Rejects with the backend's message (e.g. the request already ended). */
  respond(id: number, allow: boolean): Promise<void> {
    return this.api.boardConfirmRespond(id, allow);
  }

  private init(): void {
    if (this.started) return;
    this.started = true;
    let heard = false;
    try {
      this.api
        .onBoardConfirms((e) => {
          heard = true;
          this.all.set(e.confirms);
        })
        .catch(() => {});
      this.api
        .boardConfirms()
        .then((list) => {
          // An event that arrived meanwhile is newer than this fetch.
          if (!heard) this.all.set(list);
        })
        .catch(() => {});
    } catch {
      // No board backend (tests with a partial API): nothing to show.
    }
  }
}
