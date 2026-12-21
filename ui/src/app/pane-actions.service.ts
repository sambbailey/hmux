import { Injectable } from '@angular/core';
import type { AgentDto } from './api.service';

/** What a pane's ⋯ menu asks the app to do (the account rows run in the menu; failures come back here). */
export type PaneAction = 'rename' | 'restart' | 'stop' | 'remove' | 'reload' | 'login-terminal' | 'login-failed' | 'logout-failed';

type Handler = (action: PaneAction, agent: AgentDto, err?: unknown) => void;

/** Carries a pane's ⋯ menu picks up to the app (the menu sits inside cells that can't reach it). */
@Injectable({ providedIn: 'root' })
export class PaneActions {
  private handler: Handler | null = null;

  /** The app's handler; set once at start-up. */
  handle(fn: Handler): void {
    this.handler = fn;
  }

  act(action: PaneAction, agent: AgentDto, err?: unknown): void {
    this.handler?.(action, agent, err);
  }
}
