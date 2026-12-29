import type { TicketRef } from './api.service';
import { Inject, Injectable, InjectionToken, Signal, WritableSignal, computed, signal } from '@angular/core';

/** What raised it: an agent alert (needs you / done), a failed command or an app message. */
export type NotificationKind = 'needs-you' | 'done' | 'failed' | 'info';

/** One entry in the notification center (top right). */
export interface AppNotification {
  id: number;
  kind: NotificationKind;
  title: string;
  body: string;
  /** The tab it is about; clicking the entry opens it. */
  agentId?: string;
  /** The board ticket it is about; clicking the entry opens it in place of the tab. */
  ticket?: TicketRef;
  /** Epoch ms when it arrived. */
  at: number;
  /** Seen: clicked (here or on its toast) or dismissed. */
  read: boolean;
}

export type NewNotification = Omit<AppNotification, 'id' | 'at' | 'read'>;

/** Oldest entries fall off past this many. */
export const MAX_NOTIFICATIONS = 100;

/** localStorage key the list survives restarts under. */
export const NOTIFICATIONS_KEY = 'hmux.notifications';

export type NotificationStore = Pick<Storage, 'getItem' | 'setItem'>;

/** Where the list is kept between runs (localStorage; tests swap it). */
export const NOTIFICATION_STORE = new InjectionToken<NotificationStore>('NotificationStore', {
  providedIn: 'root',
  factory: () => localStorage,
});

const KINDS: readonly string[] = ['needs-you', 'done', 'failed', 'info'];

/** A stored entry, if it still has the shape the center needs. */
function parseEntry(v: unknown): AppNotification | null {
  if (!v || typeof v !== 'object') return null;
  const o = v as Record<string, unknown>;
  if (typeof o['id'] !== 'number' || typeof o['at'] !== 'number') return null;
  if (typeof o['kind'] !== 'string' || !KINDS.includes(o['kind'])) return null;
  if (typeof o['title'] !== 'string' || typeof o['body'] !== 'string') return null;
  const agentId = typeof o['agentId'] === 'string' ? o['agentId'] : undefined;
  const t = o['ticket'];
  const ticket =
    t && typeof t === 'object' && typeof (t as TicketRef).workspaceId === 'string' && typeof (t as TicketRef).ticketId === 'number'
      ? { workspaceId: (t as TicketRef).workspaceId, ticketId: (t as TicketRef).ticketId }
      : undefined;
  return {
    id: o['id'],
    kind: o['kind'] as NotificationKind,
    title: o['title'],
    body: o['body'],
    ...(agentId ? { agentId } : {}),
    ...(ticket ? { ticket } : {}),
    at: o['at'],
    read: o['read'] === true,
  };
}

function load(store: NotificationStore): AppNotification[] {
  try {
    const v: unknown = JSON.parse(store.getItem(NOTIFICATIONS_KEY) ?? '[]');
    if (!Array.isArray(v)) return [];
    return v.map(parseEntry).filter((n): n is AppNotification => n !== null).slice(0, MAX_NOTIFICATIONS);
  } catch {
    return [];
  }
}

/**
 * Every notification hmux raises, newest first. A toast is only a brief look
 * at an entry here: it stays unread until the owner clicks it (on the toast
 * or in the center), however the toast went away.
 *
 * The list (read and unread) is kept in localStorage, so it survives a
 * restart; links to tabs that are gone by then are dropped (`keepAgents`).
 */
@Injectable({ providedIn: 'root' })
export class NotificationCenter {
  private readonly list: WritableSignal<AppNotification[]>;
  readonly items: Signal<AppNotification[]>;
  readonly unread = computed(() => this.list().filter((n) => !n.read).length);
  /** Ids keep counting up from the saved ones. */
  private seq: number;

  constructor(@Inject(NOTIFICATION_STORE) private readonly store: NotificationStore) {
    const saved = load(store);
    this.list = signal(saved);
    this.items = this.list.asReadonly();
    this.seq = saved.reduce((m, n) => Math.max(m, n.id), 0);
  }

  add(n: NewNotification, now = Date.now()): number {
    const id = ++this.seq;
    this.update((l) => [{ ...n, id, at: now, read: false }, ...l].slice(0, MAX_NOTIFICATIONS));
    return id;
  }

  markRead(id: number): void {
    if (!this.list().some((n) => n.id === id && !n.read)) return;
    this.update((l) => l.map((n) => (n.id === id ? { ...n, read: true } : n)));
  }

  /** The owner is looking at this tab: its unread entries are seen. */
  markAgentRead(agentId: string): void {
    this.markWhere((n) => n.agentId === agentId);
  }

  /** The owner is looking at this ticket: its unread entries are seen. */
  markTicketRead(workspaceId: string, ticketId: number): void {
    this.markWhere((n) => n.ticket?.workspaceId === workspaceId && n.ticket.ticketId === ticketId);
  }

  private markWhere(match: (n: AppNotification) => boolean): void {
    if (!this.list().some((n) => !n.read && match(n))) return;
    this.update((l) => l.map((n) => (!n.read && match(n) ? { ...n, read: true } : n)));
  }

  markAllRead(): void {
    if (!this.unread()) return;
    this.update((l) => l.map((n) => (n.read ? n : { ...n, read: true })));
  }

  remove(id: number): void {
    if (!this.list().some((n) => n.id === id)) return;
    this.update((l) => l.filter((n) => n.id !== id));
  }

  clear(): void {
    if (!this.list().length) return;
    this.update(() => []);
  }

  /** A closed tab's entries can no longer open it: drop the link, keep the entry. */
  forgetAgent(agentId: string): void {
    if (!this.list().some((n) => n.agentId === agentId)) return;
    this.update((l) => l.map((n) => (n.agentId === agentId ? unlink(n) : n)));
  }

  /**
   * Drop the links of entries whose tab is not among `live` (the tabs that
   * exist now; after a restart, ones removed meanwhile are gone). The entries
   * themselves stay.
   */
  keepAgents(live: ReadonlySet<string>): void {
    const dead = (n: AppNotification) => n.agentId !== undefined && !live.has(n.agentId);
    if (!this.list().some(dead)) return;
    this.update((l) => l.map((n) => (dead(n) ? unlink(n) : n)));
  }

  private update(f: (l: AppNotification[]) => AppNotification[]): void {
    this.list.update(f);
    try {
      this.store.setItem(NOTIFICATIONS_KEY, JSON.stringify(this.list()));
    } catch {
      // Storage full or unavailable: the in-memory list still works.
    }
  }
}

function unlink(n: AppNotification): AppNotification {
  const { agentId: _, ...rest } = n;
  return rest;
}

/** "now", "5m", "3h", "2d" since `at`. */
export function ago(at: number, now: number): string {
  const s = Math.max(0, Math.floor((now - at) / 1000));
  if (s < 60) return 'now';
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h`;
  return `${Math.floor(h / 24)}d`;
}
