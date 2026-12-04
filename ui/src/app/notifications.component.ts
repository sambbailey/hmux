import { ChangeDetectionStrategy, Component, ElementRef, afterRenderEffect, inject, input, output, signal, viewChild } from '@angular/core';
import type { TicketRef } from './api.service';
import { AppNotification, NotificationCenter, ago } from './notifications.service';

/**
 * Title-bar bell (top right): an unread count, and a panel listing every
 * notification newest first. Clicking an entry marks it read and, for an
 * agent alert, opens that tab. Esc or a click outside closes the panel.
 */
@Component({
  selector: 'hmx-notifications',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '(document:pointerdown)': 'onDocPointer($event)' },
  template: `
    <button
      #trigger
      type="button"
      class="bell"
      [class.open]="open()"
      [title]="center.unread() ? center.unread() + ' unread notification' + (center.unread() === 1 ? '' : 's') : 'Notifications'"
      [attr.aria-label]="'Notifications' + (center.unread() ? ', ' + center.unread() + ' unread' : '')"
      aria-haspopup="dialog"
      [attr.aria-expanded]="open()"
      (click)="toggle()"
    >
      <svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/></svg>
      @if (center.unread(); as n) {
        <span class="badge mono" aria-hidden="true">{{ n > 99 ? '99+' : n }}</span>
      }
    </button>
    @if (open()) {
      <div #panel class="panel hmx-pop" role="dialog" aria-label="Notifications" tabindex="-1" (keydown)="onKeydown($event)">
        <div class="head">
          <span class="title">Notifications</span>
          @if (center.unread()) {
            <button type="button" class="link mark-all" (click)="center.markAllRead()">Mark all read</button>
          }
          @if (center.items().length) {
            <button type="button" class="link clear" (click)="center.clear()">Clear</button>
          }
        </div>
        @if (center.items().length) {
          <ul class="list">
            @for (n of center.items(); track n.id) {
              <li class="item" [class.unread]="!n.read" [attr.data-kind]="n.kind">
                <button type="button" class="entry" (click)="choose(n)" [title]="n.ticket ? 'Open this ticket' : n.agentId ? 'Open this tab' : ''">
                  <span class="mark" aria-hidden="true"></span>
                  <span class="text">
                    <span class="t">{{ heading(n) }}</span>
                    @if (n.body) {
                      <span class="b">{{ n.body }}</span>
                    }
                  </span>
                  <span class="when mono">{{ when(n) }}</span>
                  @if (!n.read) {
                    <span class="sr-only">unread</span>
                  }
                </button>
                <button type="button" class="x" aria-label="Remove notification" (click)="center.remove(n.id)">
                  <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
                </button>
              </li>
            }
          </ul>
        } @else {
          <p class="empty hmx-pop-muted">No notifications. Agents that finish or need you, and ticket updates, show up here.</p>
        }
      </div>
    }
  `,
  styles: `
    :host { position: relative; display: flex; flex: none; align-items: center; }
    button { font: inherit; color: inherit; cursor: default; }
    .bell {
      position: relative; display: grid; place-items: center; width: 30px; height: 30px; padding: 0;
      border: none; border-radius: 8px; background: transparent; color: var(--text-3);
      transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    .bell:hover { background: var(--hover); color: var(--text); }
    .bell:active, .bell.open { background: var(--selected); color: var(--text); }
    .bell:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    .badge {
      position: absolute; top: 0; right: -1px; min-width: 16px; height: 16px; padding: 0 4px; box-sizing: border-box;
      border-radius: 8px; background: var(--st-needs-you); color: var(--on-badge);
      box-shadow: 0 0 0 2px var(--pane-bg); /* a ring cuts it from the bell outline */
      font-size: 10.5px; line-height: 16px; font-weight: 700; text-align: center; pointer-events: none;
    }
    /* white-space: the title bar (.chrome) is nowrap; without the reset the
       empty-state text runs out of the panel and bodies can't wrap. */
    .panel { position: absolute; top: calc(100% + 4px); right: 0; width: 340px; padding: 6px; outline: none; white-space: normal; }
    .head { display: flex; align-items: center; gap: 4px; padding: 4px 6px 6px 8px; }
    .title { flex: 1; font-weight: 600; }
    .link {
      padding: 2px 6px; border: 0; border-radius: 5px; background: transparent; color: var(--text-3);
      font-size: calc(11.5px * var(--text-scale, 1));
    }
    .link:hover { background: var(--hover); color: var(--text); }
    .list { list-style: none; margin: 0; padding: 0; max-height: min(420px, 70vh); overflow-y: auto; }
    .item { position: relative; display: flex; align-items: stretch; border-radius: 8px; }
    .item:hover { background: var(--hover); }
    .entry {
      flex: 1; min-width: 0; display: flex; align-items: flex-start; gap: 10px; padding: 8px 4px 8px 8px;
      border: 0; background: transparent; text-align: left; color: var(--text-2);
    }
    .item.unread .entry { color: var(--text); }
    .mark { flex: none; width: 7px; height: 7px; margin-top: 5px; border-radius: 50%; background: transparent; }
    .item.unread[data-kind='needs-you'] .mark { background: var(--st-needs-you); }
    .item.unread[data-kind='done'] .mark { background: var(--st-done); }
    .item.unread[data-kind='info'] .mark { background: var(--text-3); }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
    .t { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .item.unread .t { font-weight: 600; }
    .b { color: var(--text-3); overflow: hidden; text-overflow: ellipsis; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; }
    .when { flex: none; color: var(--text-3); font-size: calc(10.5px * var(--text-scale, 1)); margin-top: 2px; }
    .x {
      flex: none; align-self: center; display: grid; place-items: center; width: 22px; height: 22px; margin-right: 4px;
      border: 0; border-radius: 6px; background: transparent; color: var(--text-3); opacity: 0;
    }
    .item:hover .x, .x:focus-visible { opacity: 1; }
    .x:hover { background: var(--selected); color: var(--text); }
    .entry:focus-visible, .link:focus-visible, .x:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; border-radius: 8px; }
    .empty { margin: 0; padding: 14px 8px 12px; text-align: center; }
    .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
    @media (prefers-reduced-motion: reduce) { .panel { animation: none; } }
  `,
})
export class NotificationsComponent {
  protected readonly center = inject(NotificationCenter);
  /** Open this agent's tab. */
  readonly openAgent = output<string>();
  /** Open this ticket on its board (wins over the tab for a ticket alert). */
  readonly openTicket = output<TicketRef>();
  /** Workspace names by id, so a ticket alert says which workspace its ticket is in. */
  readonly workspaceNames = input<Readonly<Record<string, string>>>({});
  readonly open = signal(false);
  /** Re-read on each open so the relative times are fresh. */
  private readonly now = signal(Date.now());

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly panelRef = viewChild<ElementRef<HTMLElement>>('panel');
  private readonly triggerRef = viewChild.required<ElementRef<HTMLButtonElement>>('trigger');

  constructor() {
    afterRenderEffect(() => {
      this.panelRef()?.nativeElement.focus({ preventScroll: true });
    });
  }

  /** A ticket alert leads with its workspace ("agmen · T-2 needs you"). */
  protected heading(n: AppNotification): string {
    const name = n.ticket ? this.workspaceNames()[n.ticket.workspaceId] : undefined;
    return name ? `${name} · ${n.title}` : n.title;
  }

  toggle(): void {
    if (this.open()) this.close();
    else {
      this.now.set(Date.now());
      this.open.set(true);
    }
  }

  close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.triggerRef().nativeElement.focus();
  }

  choose(n: AppNotification): void {
    this.center.markRead(n.id);
    if (n.ticket) {
      this.close();
      this.openTicket.emit(n.ticket);
    } else if (n.agentId) {
      this.close();
      this.openAgent.emit(n.agentId);
    }
  }

  protected when(n: AppNotification): string {
    return ago(n.at, this.now());
  }

  protected onKeydown(e: KeyboardEvent): void {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    this.close(true);
  }

  protected onDocPointer(e: PointerEvent): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close();
  }
}
