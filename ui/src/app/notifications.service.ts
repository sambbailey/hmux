import { Injectable, computed, signal } from '@angular/core';

/** What raised it: an agent alert (needs you / done) or an app message. */
export type NotificationKind = 'needs-you' | 'done' | 'info';

/** One entry in the notification center (top right). */
export interface AppNotification {
  id: number;
  kind: NotificationKind;
  title: string;
  body: string;
  /** The tab it is about; clicking the entry opens it. */
  agentId?: string;
  /** Epoch ms when it arrived. */
  at: number;
  /** Seen: clicked (here or on its toast) or dismissed. */
  read: boolean;
}

export type NewNotification = Omit<AppNotification, 'id' | 'at' | 'read'>;

/** Oldest entries fall off past this many. */
export const MAX_NOTIFICATIONS = 100;

/**
 * Every notification hmux raises, newest first. A toast is only a brief look
 * at an entry here: it stays unread until the owner clicks it (on the toast
 * or in the center), however the toast went away.
 */
@Injectable({ providedIn: 'root' })
export class NotificationCenter {
  private seq = 0;
  private readonly list = signal<AppNotification[]>([]);
  readonly items = this.list.asReadonly();
  readonly unread = computed(() => this.list().filter((n) => !n.read).length);

  add(n: NewNotification, now = Date.now()): number {
    const id = ++this.seq;
    this.list.update((l) => [{ ...n, id, at: now, read: false }, ...l].slice(0, MAX_NOTIFICATIONS));
    return id;
  }

  markRead(id: number): void {
    if (!this.list().some((n) => n.id === id && !n.read)) return;
    this.list.update((l) => l.map((n) => (n.id === id ? { ...n, read: true } : n)));
  }

  markAllRead(): void {
    if (!this.unread()) return;
    this.list.update((l) => l.map((n) => (n.read ? n : { ...n, read: true })));
  }

  remove(id: number): void {
    this.list.update((l) => l.filter((n) => n.id !== id));
  }

  clear(): void {
    this.list.set([]);
  }

  /** A closed tab's entries can no longer open it: drop the link, keep the entry. */
  forgetAgent(agentId: string): void {
    if (!this.list().some((n) => n.agentId === agentId)) return;
    this.list.update((l) => l.map((n) => (n.agentId === agentId ? { ...n, agentId: undefined } : n)));
  }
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
