import { Inject, Injectable, InjectionToken, signal } from '@angular/core';

/** Where open ticket tabs are kept between launches (tests pass their own). */
export const TICKET_TABS_STORAGE = new InjectionToken<Storage>('ticket tabs storage', { providedIn: 'root', factory: () => localStorage });

const KEY = 'hmux.ticketTabs.';

/**
 * Tickets opened in their own tab, per workspace, in the order they were
 * opened, and which one is on screen. Frontend only: the list is kept in
 * storage so it survives a reload; the tab that was showing does not.
 */
@Injectable({ providedIn: 'root' })
export class TicketTabsService {
  private readonly lists = signal<Record<string, number[]>>({});
  /** The ticket tab on screen, if any. */
  readonly active = signal<{ ws: string; id: number } | null>(null);
  /** Tabs opened to plan with Claude whose planner hasn't been opened yet (`ws:id`; in memory only). */
  private readonly planWanted = signal<ReadonlySet<string>>(new Set());
  /** The ticket tab each workspace last showed, so switching back restores it. */
  private readonly lastActive = signal<Record<string, number | null>>({});

  constructor(@Inject(TICKET_TABS_STORAGE) private readonly storage: Storage) {}

  tabs(ws: string): number[] {
    const known = this.lists()[ws];
    return known ?? this.read(ws);
  }

  open(ws: string, id: number, opts?: { plan?: boolean }): void {
    if (opts?.plan) this.planWanted.update((s) => new Set(s).add(`${ws}:${id}`));
    const cur = this.tabs(ws);
    if (!cur.includes(id)) this.write(ws, [...cur, id]);
    this.activate(ws, id);
  }

  /** The tab was opened to plan with Claude and its planner isn't open yet. */
  wantsPlan(ws: string, id: number): boolean {
    return this.planWanted().has(`${ws}:${id}`);
  }

  clearPlan(ws: string, id: number): void {
    const key = `${ws}:${id}`;
    if (!this.planWanted().has(key)) return;
    this.planWanted.update((s) => {
      const n = new Set(s);
      n.delete(key);
      return n;
    });
  }

  activate(ws: string, id: number | null): void {
    this.lastActive.update((m) => ({ ...m, [ws]: id }));
    if (id !== null) this.active.set({ ws, id });
    else if (this.active()?.ws === ws) this.active.set(null);
  }

  /** Take the ticket tab off screen (switching workspace) without forgetting it. */
  hide(): void {
    this.active.set(null);
  }

  activeFor(ws: string): number | null {
    return this.lastActive()[ws] ?? null;
  }

  close(ws: string, id: number): void {
    this.write(ws, this.tabs(ws).filter((x) => x !== id));
    if (this.activeFor(ws) === id) this.activate(ws, null);
  }

  prune(ws: string, existing: ReadonlySet<number>): void {
    const cur = this.tabs(ws);
    const keep = cur.filter((id) => existing.has(id));
    if (keep.length === cur.length) return;
    this.write(ws, keep);
    const a = this.activeFor(ws);
    if (a !== null && !existing.has(a)) this.activate(ws, null);
  }

  private read(ws: string): number[] {
    try {
      const v: unknown = JSON.parse(this.storage.getItem(KEY + ws) ?? '[]');
      return Array.isArray(v) ? v.filter((x): x is number => typeof x === 'number') : [];
    } catch {
      return [];
    }
  }

  private write(ws: string, ids: number[]): void {
    this.lists.update((m) => ({ ...m, [ws]: ids }));
    try {
      if (ids.length) this.storage.setItem(KEY + ws, JSON.stringify(ids));
      else this.storage.removeItem(KEY + ws);
    } catch {
      /* storage unavailable */
    }
  }
}
