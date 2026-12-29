import { Injectable, signal } from '@angular/core';

const SHARE_KEY = 'hmux.overview.panelShare';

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

  /** The panel's part of the window, 0 to 1, once it was dragged; remembered across launches. */
  readonly share = signal(savedShare());

  /** null: the usual width again. */
  setShare(share: number | null): void {
    this.share.set(share);
    try {
      if (share === null) localStorage.removeItem(SHARE_KEY);
      else localStorage.setItem(SHARE_KEY, String(share));
    } catch {
      /* storage off: it still changes until hmux quits */
    }
  }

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

function savedShare(): number | null {
  try {
    const n = Number(localStorage.getItem(SHARE_KEY));
    return n > 0 && n < 1 ? n : null;
  } catch {
    return null;
  }
}
