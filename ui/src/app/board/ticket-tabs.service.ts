import { Inject, Injectable, InjectionToken, signal } from '@angular/core';

/** Where open ticket tabs are kept between launches (tests pass their own). */
export const TICKET_TABS_STORAGE = new InjectionToken<Storage>('ticket tabs storage', { providedIn: 'root', factory: () => localStorage });

const KEY = 'hmux.ticketTabs.';

/** The tab of a ticket not written yet (tickets count from 1). One per workspace, never stored. */
export const NEW_TICKET = 0;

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

  /** Tabs whose identity isn't their ticket number: ones that began blank (`ws:id` → key). */
  private readonly keys = new Map<string, string>();
  private readonly blanks = new Map<string, number>();
  /** Tickets just made from a blank tab that no board list has shown yet (`ws:id`). */
  private readonly unseen = new Set<string>();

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

  /** Show the blank tab, adding it if this workspace has none. */
  openNew(ws: string, opts?: { plan?: boolean }): void {
    this.open(ws, NEW_TICKET, opts);
  }

  /** Add the blank tab without showing it (it holds words from before). */
  restoreNew(ws: string): void {
    const cur = this.tabs(ws);
    if (!cur.includes(NEW_TICKET)) this.write(ws, [...cur, NEW_TICKET]);
  }

  /** The blank tab's ticket exists now: the same tab goes on as `id`. */
  promote(ws: string, id: number): void {
    this.keys.set(`${ws}:${id}`, this.keyOf(ws, NEW_TICKET));
    this.blanks.set(ws, (this.blanks.get(ws) ?? 0) + 1);
    this.unseen.add(`${ws}:${id}`);
    const cur = this.tabs(ws);
    if (cur.includes(NEW_TICKET)) this.write(ws, cur.map((x) => (x === NEW_TICKET ? id : x)));
    if (this.wantsPlan(ws, NEW_TICKET)) {
      this.clearPlan(ws, NEW_TICKET);
      this.planWanted.update((s) => new Set(s).add(`${ws}:${id}`));
    }
    if (this.activeFor(ws) === NEW_TICKET) {
      this.lastActive.update((m) => ({ ...m, [ws]: id }));
      if (this.active()?.ws === ws) this.active.set({ ws, id });
    }
  }

  /** What identifies a tab while it is open; a blank tab keeps its key once it has a ticket. */
  keyOf(ws: string, id: number): string {
    if (id === NEW_TICKET) return `${ws}:new:${this.blanks.get(ws) ?? 0}`;
    return this.keys.get(`${ws}:${id}`) ?? `${ws}:${id}`;
  }

  /** This tab was the blank one before it had a ticket. */
  beganBlank(ws: string, id: number): boolean {
    return this.keys.has(`${ws}:${id}`);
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
    // A list fetched before a ticket was made lacks it: that isn't a deletion.
    const stays = (id: number): boolean => id === NEW_TICKET || existing.has(id) || this.unseen.has(`${ws}:${id}`);
    const keep = cur.filter(stays);
    for (const id of existing) this.unseen.delete(`${ws}:${id}`);
    if (keep.length === cur.length) return;
    this.write(ws, keep);
    const a = this.activeFor(ws);
    if (a !== null && !keep.includes(a)) this.activate(ws, null);
  }

  private read(ws: string): number[] {
    try {
      const v: unknown = JSON.parse(this.storage.getItem(KEY + ws) ?? '[]');
      return Array.isArray(v) ? v.filter((x): x is number => typeof x === 'number' && x !== NEW_TICKET) : [];
    } catch {
      return [];
    }
  }

  private write(ws: string, ids: number[]): void {
    this.lists.update((m) => ({ ...m, [ws]: ids }));
    const kept = ids.filter((id) => id !== NEW_TICKET);
    try {
      if (kept.length) this.storage.setItem(KEY + ws, JSON.stringify(kept));
      else this.storage.removeItem(KEY + ws);
    } catch {
      /* storage unavailable */
    }
  }
}
