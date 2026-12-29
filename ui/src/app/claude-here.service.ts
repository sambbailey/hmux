import { Injectable, signal } from '@angular/core';
import type { AgentDto } from './api.service';

/** This app's id and computer name (`app_install_id`). */
export interface Install {
  id: string;
  name: string;
}

/** Why Claude for a tab is not running here. `detail` stays on this Mac. */
export interface HereFailure {
  reason: 'link_lost' | 'not_installed' | 'crashed' | 'start';
  detail?: string;
}

/** What a pane needs to know about Claude run on a Mac for a remote's tab (`runOn`). */
@Injectable({ providedIn: 'root' })
export class ClaudeHere {
  readonly install = signal<Install | null>(null);
  /** By agent id. */
  readonly failures = signal<Record<string, HereFailure>>({});

  /** The tab's Claude runs on this Mac. */
  mine(a: AgentDto): boolean {
    return !!a.runOn && a.runOn.appId === this.install()?.id;
  }

  /** The name of the other Mac the tab's Claude runs on, else null. */
  elsewhere(a: AgentDto): string | null {
    return a.runOn && !this.mine(a) ? a.runOn.name : null;
  }

  fail(agentId: string, failure: HereFailure): void {
    this.failures.update((m) => ({ ...m, [agentId]: failure }));
  }

  /** The tab is being tried again. Why a start failed stays said until one succeeds. */
  retry(agentId: string): void {
    if (this.failures()[agentId]?.reason !== 'start') this.clear(agentId);
  }

  clear(agentId: string): void {
    if (this.failures()[agentId]) this.failures.update(({ [agentId]: _gone, ...rest }) => rest);
  }
}
