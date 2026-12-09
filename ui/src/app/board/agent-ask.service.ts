import { Injectable, Signal, inject, signal } from '@angular/core';
import { HmuxApi, OpenAskDto } from '../api.service';

/**
 * The `ticket_ask` each ticket agent is waiting on, for its own tab. Fetched
 * when the tab first asks, then again on every board change (the board emits
 * one when an ask opens and when it is answered anywhere).
 */
@Injectable({ providedIn: 'root' })
export class AgentAskService {
  private readonly api = inject(HmuxApi);
  private readonly asks = new Map<string, ReturnType<typeof signal<OpenAskDto | null>>>();
  private listening = false;

  /** `agentId`'s open question, or null. */
  forAgent(agentId: string): Signal<OpenAskDto | null> {
    let s = this.asks.get(agentId);
    if (!s) {
      s = signal<OpenAskDto | null>(null);
      this.asks.set(agentId, s);
      void this.fetch(agentId);
    }
    this.listen();
    return s;
  }

  /** The owner answered from this tab: hide the card now, before the board event lands. */
  clear(agentId: string): void {
    this.asks.get(agentId)?.set(null);
  }

  private async fetch(agentId: string): Promise<void> {
    try {
      const a = await this.api.ticketOpenAsk(agentId);
      this.asks.get(agentId)?.set(a);
    } catch {
      // No ticket backend (tests with a partial API): nothing to show.
    }
  }

  private listen(): void {
    if (this.listening) return;
    this.listening = true;
    try {
      this.api
        .onBoardChanged(() => {
          for (const id of this.asks.keys()) void this.fetch(id);
        })
        .catch(() => {});
    } catch {
      // see fetch
    }
  }
}
