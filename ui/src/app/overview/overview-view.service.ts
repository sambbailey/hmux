import { Injectable, signal } from '@angular/core';
import type { TicketAt } from './open-tickets.service';
import { clearedKey, Group } from './sidebar-model';

const KEY = 'hmux.overview.';
const DAY_MS = 24 * 60 * 60 * 1000;
export const WIDTH = { usual: 320, min: 260, max: 480 };

/**
 * Overview: every agent in a sidebar, and the picked one beside it. It lies over
 * whatever is open (tabs, board, Git) and changes none of it. ⌥⌘0 toggles it.
 * What it remembers is this window's own, across launches.
 */
@Injectable({ providedIn: 'root' })
export class OverviewViewService {
  readonly visible = signal(false);
  /** The agent open beside the sidebar. */
  readonly panel = signal<string | null>(null);
  /** The subagent of a terminal tab shown there instead of its output. */
  readonly sub = signal<string | null>(null);
  /** A merged ticket's row, open instead of an agent. */
  readonly merged = signal<string | null>(null);

  /** Workspaces folded (true) or opened by hand. */
  readonly folds = signal(savedFolds());
  readonly width = signal(savedWidth());
  /** Collapsed to icons; apart from the workspace sidebar's own. */
  readonly rail = signal(read('rail') === true);
  /** Merged tickets the owner has done with, by `clearedKey`. */
  readonly cleared = signal<ReadonlySet<string>>(savedCleared());

  /** The wall's side panel; goes with it. */
  readonly share = signal<number | null>(readShare());
  setShare(share: number | null): void {
    this.share.set(share);
    try {
      if (share === null) localStorage.removeItem('hmux.overview.panelShare');
      else localStorage.setItem('hmux.overview.panelShare', String(share));
    } catch {
      /* storage off */
    }
  }

  isFolded({ ws, counts }: Group): boolean {
    return this.folds()[ws.id] ?? counts.quiet + counts.working + counts.done === 0;
  }

  toggleFold(group: Group): void {
    const folded = !this.isFolded(group);
    this.folds.update((f) => ({ ...f, [group.ws.id]: folded }));
    write('folds', this.folds());
  }

  /** null: the usual width again. */
  setWidth(px: number | null): void {
    this.width.set(clampWidth(px ?? WIDTH.usual));
    write('width', px === null ? null : this.width());
  }

  toggleRail(): void {
    this.rail.update((r) => !r);
    write('rail', this.rail() || null);
  }

  clear(tickets: TicketAt[]): void {
    this.cleared.update((c) => new Set([...c, ...tickets.map(clearedKey)]));
    write('cleared', [...this.cleared()]);
  }

  open(): void {
    this.visible.set(true);
  }

  /** Open an agent beside the sidebar, or one of a terminal tab's subagents. */
  show(agentId: string, sub: string | null = null): void {
    this.merged.set(null);
    this.panel.set(agentId);
    this.sub.set(sub);
  }

  showMerged(row: string): void {
    this.panel.set(null);
    this.sub.set(null);
    this.merged.set(row);
  }

  close(): void {
    this.panel.set(null);
    this.merged.set(null);
    this.visible.set(false);
  }
}

function readShare(): number | null {
  const n = read('panelShare');
  return typeof n === 'number' && n > 0 && n < 1 ? n : null;
}

function clampWidth(px: number): number {
  return Math.min(WIDTH.max, Math.max(WIDTH.min, Math.round(px)));
}

function savedWidth(): number {
  const n = read('width');
  return typeof n === 'number' ? clampWidth(n) : WIDTH.usual;
}

function savedFolds(): Readonly<Record<string, boolean>> {
  const f = read('folds');
  return f && typeof f === 'object' ? Object.fromEntries(Object.entries(f).filter(([, v]) => typeof v === 'boolean')) : {};
}

/** A ticket is listed for a day: older keys name none. */
function savedCleared(): ReadonlySet<string> {
  const c = read('cleared');
  const from = Date.now() - DAY_MS;
  return new Set(Array.isArray(c) ? c.filter((k) => typeof k === 'string' && Number(k.slice(k.lastIndexOf(':') + 1)) >= from) : []);
}

function read(name: string): unknown {
  try {
    return JSON.parse(localStorage.getItem(KEY + name) ?? 'null');
  } catch {
    return null;
  }
}

/** Storage off: it still holds until hmux quits. */
function write(name: string, value: unknown): void {
  try {
    if (value === null) localStorage.removeItem(KEY + name);
    else localStorage.setItem(KEY + name, JSON.stringify(value));
  } catch {
    /* see above */
  }
}
