import { Injectable, Signal, computed, inject, signal } from '@angular/core';
import { AboutYouDto, HmuxApi, RuleSuggestionDto } from './api.service';

/**
 * The rules about the owner, and the suggestions waiting on cards. Fetched
 * once on first use, then kept current by `about-you-changed` (which always
 * carries the whole state).
 */
@Injectable({ providedIn: 'root' })
export class AboutYouService {
  private readonly api = inject(HmuxApi);
  private readonly current = signal<AboutYouDto | null>(null);
  readonly state: Signal<AboutYouDto | null> = this.current.asReadonly();
  private started = false;
  private readonly byAgent = new Map<string, Signal<RuleSuggestionDto[]>>();

  /** `agentId`'s waiting suggestions, oldest first. */
  forAgent(agentId: string): Signal<RuleSuggestionDto[]> {
    this.init();
    let s = this.byAgent.get(agentId);
    if (!s) {
      s = computed(() =>
        (this.current()?.suggestions ?? []).filter((r) => r.agentId === agentId).sort((a, b) => a.id - b.id),
      );
      this.byAgent.set(agentId, s);
    }
    return s;
  }

  /** These reject with the backend's message. */
  answer(id: number, everywhere: boolean, text: string): Promise<void> {
    return this.api.aboutYouAnswer(id, everywhere, text);
  }

  updateRule(old: string, next: string | null): Promise<void> {
    return this.api.aboutYouUpdateRule(old, next);
  }

  setEnabled(on: boolean): Promise<void> {
    return this.api.aboutYouSetEnabled(on);
  }

  init(): void {
    if (this.started) return;
    this.started = true;
    let heard = false;
    try {
      this.api
        .onAboutYouChanged((e) => {
          heard = true;
          this.current.set(e);
        })
        .catch(() => {});
      this.api
        .aboutYou()
        .then((dto) => {
          // An event that arrived meanwhile is newer than this fetch.
          if (!heard) this.current.set(dto);
        })
        .catch(() => {});
    } catch {
      // No About you backend (tests with a partial API): nothing to show.
    }
  }
}
