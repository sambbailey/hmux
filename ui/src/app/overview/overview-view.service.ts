import { Injectable, signal } from '@angular/core';

/**
 * Overview: every workspace and its agents on one screen. It lies over whatever
 * is open (tabs, board, Git) and changes none of it. ⌥⌘0 toggles it.
 */
@Injectable({ providedIn: 'root' })
export class OverviewViewService {
  readonly visible = signal(false);
  /** The agent open in the side panel. */
  readonly panel = signal<string | null>(null);
  /** The subagent of a terminal tab shown there instead of its output. */
  readonly sub = signal<string | null>(null);

  open(): void {
    this.visible.set(true);
  }

  /** Open an agent beside the wall, or one of a terminal tab's subagents. */
  show(agentId: string, sub: string | null = null): void {
    this.panel.set(agentId);
    this.sub.set(sub);
  }

  close(): void {
    this.panel.set(null);
    this.visible.set(false);
  }
}
