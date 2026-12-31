import { Injectable, computed, inject, signal } from '@angular/core';
import { AgentToastEvent } from './api.service';
import { NotificationCenter } from './notifications.service';

/** An agent alert toast with a local id for keyed rendering and timers, and its notification center entry. */
export type AgentToast = AgentToastEvent & { agentId: string; id: number; nid: number };

/** How long a toast stays before it fades. */
const SHOWN_MS = 6000;
/** Agent toasts on screen at once; a newer one pushes the oldest out. */
const MAX_AGENT_TOASTS = 3;

/**
 * The in-app toasts: one notice ("Updated to hmux 0.3.8", board messages)
 * and up to three agent alerts. Every toast also goes to the notification
 * center; one that times out or is pushed out stays unread there.
 *
 * A held notice ("Disk full, changes not saved") stays until it is released:
 * no timer. It shares the notice's place: a passing notice covers it for its
 * few seconds, then it shows again.
 */
@Injectable({ providedIn: 'root' })
export class Toasts {
  private readonly notifications = inject(NotificationCenter);
  /** Bottom-right notice; fades after a few seconds. */
  readonly notice = signal<string | null>(null);
  readonly agents = signal<AgentToast[]>([]);
  private noticeTimer: ReturnType<typeof setTimeout> | undefined;
  /** The notice's notification center entry. */
  private noticeNid: number | undefined;
  private seq = 0;
  private timers = new Map<number, ReturnType<typeof setTimeout>>();
  /** What is held, shown or dismissed; null when nothing is. */
  private holding: string | null = null;
  private heldNid: number | undefined;
  /** The held notice while on screen (its × hides it until held anew). */
  readonly held = signal<string | null>(null);
  /** What the one notice place shows. */
  readonly shown = computed(() => this.notice() ?? this.held());

  /** Keep `text` up until [`release`]; one notification center entry each time it starts. */
  hold(text: string): void {
    if (this.holding === text) return;
    if (this.heldNid !== undefined) this.notifications.markRead(this.heldNid);
    this.holding = text;
    this.heldNid = this.notifications.add({ kind: 'info', title: text, body: '' });
    this.held.set(text);
  }

  /** Take the held notice down; its entry is read, as it no longer holds. */
  release(): void {
    if (this.holding === null) return;
    if (this.heldNid !== undefined) this.notifications.markRead(this.heldNid);
    this.holding = null;
    this.heldNid = undefined;
    this.held.set(null);
  }

  /** The × of whatever the notice place shows. */
  dismissShown(): void {
    if (this.notice() !== null) return this.dismissNotice();
    if (this.heldNid !== undefined) this.notifications.markRead(this.heldNid);
    this.held.set(null);
  }

  show(text: string): void {
    clearTimeout(this.noticeTimer);
    this.noticeNid = this.notifications.add({ kind: 'info', title: text, body: '' });
    this.notice.set(text);
    this.noticeTimer = setTimeout(() => this.notice.set(null), SHOWN_MS);
  }

  /** The notice's ×: seen, so read. */
  dismissNotice(): void {
    if (this.noticeNid !== undefined) this.notifications.markRead(this.noticeNid);
    clearTimeout(this.noticeTimer);
    this.notice.set(null);
  }

  add(e: AgentToastEvent): void {
    const nid = this.notifications.add({ kind: e.kind, title: e.title, body: e.body, ...(e.agentId ? { agentId: e.agentId } : {}), ...(e.ticket ? { ticket: e.ticket } : {}) });
    // Raised while the owner was away (a macOS banner showed) or with banners
    // off, or about no tab: it waits in the notification center, no in-app toast.
    const agentId = e.agentId;
    if (e.toast === false || !agentId) return;
    const id = ++this.seq;
    const next = [...this.agents(), { ...e, agentId, id, nid }];
    next.slice(0, -MAX_AGENT_TOASTS).forEach((t) => this.clearTimer(t.id));
    this.agents.set(next.slice(-MAX_AGENT_TOASTS));
    this.startTimer(id);
  }

  /** Hover or focus inside a toast holds it open. */
  pause(id: number): void {
    this.clearTimer(id);
  }

  resume(id: number): void {
    if (this.agents().some((t) => t.id === id)) this.startTimer(id);
  }

  /** Take a toast off screen, leaving its notification as it is. */
  dismiss(id: number): void {
    this.clearTimer(id);
    this.agents.update((l) => l.filter((t) => t.id !== id));
  }

  /** The toast was opened or closed by hand: seen, so read. */
  read(t: AgentToast): void {
    this.notifications.markRead(t.nid);
    this.dismiss(t.id);
  }

  /** Stop every timer (the window is going away). */
  clear(): void {
    clearTimeout(this.noticeTimer);
    this.timers.forEach(clearTimeout);
    this.timers.clear();
  }

  private startTimer(id: number): void {
    this.clearTimer(id);
    this.timers.set(id, setTimeout(() => this.dismiss(id), SHOWN_MS));
  }

  private clearTimer(id: number): void {
    clearTimeout(this.timers.get(id));
    this.timers.delete(id);
  }
}
