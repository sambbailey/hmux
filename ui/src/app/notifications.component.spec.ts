import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { NotificationsComponent } from './notifications.component';
import { NOTIFICATIONS_KEY, NotificationCenter } from './notifications.service';

// The notification center persists to localStorage; start each test empty.
beforeEach(() => localStorage.removeItem(NOTIFICATIONS_KEY));

@Component({
  imports: [NotificationsComponent],
  template: `<button class="outside">x</button><hmx-notifications [workspaceNames]="{ w1: 'agmen' }" (openAgent)="opened.push($event)" (openTicket)="tickets.push($event.ticketId)" />`,
})
class Host {
  opened: string[] = [];
  tickets: number[] = [];
}

async function setup() {
  const center = TestBed.inject(NotificationCenter);
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const bell = () => el.querySelector<HTMLButtonElement>('button.bell')!;
  const badge = () => el.querySelector<HTMLElement>('.badge');
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const items = () => Array.from(el.querySelectorAll<HTMLElement>('.panel .item'));
  const open = async () => {
    bell().click();
    await settle();
  };
  return { f, el, center, settle, bell, badge, panel, items, open, host: f.componentInstance };
}

describe('NotificationsComponent', () => {
  it('shows the unread count on the bell', async () => {
    const { center, settle, badge, bell } = await setup();
    expect(badge()).toBeNull();
    center.add({ kind: 'done', title: 'A', body: '' });
    center.add({ kind: 'needs-you', title: 'B', body: '' });
    await settle();
    expect(badge()!.textContent!.trim()).toBe('2');
    expect(bell().getAttribute('aria-label')).toBe('Notifications, 2 unread');
    center.markAllRead();
    await settle();
    expect(badge()).toBeNull();
  });

  it('opens a panel listing entries newest first, with an empty state', async () => {
    const { center, open, panel, items, settle, el } = await setup();
    await open();
    expect(panel()!.textContent).toContain('No notifications');
    center.add({ kind: 'done', title: 'First', body: 'b1' });
    center.add({ kind: 'info', title: 'Second', body: '' });
    await settle();
    expect(items().map((i) => i.querySelector('.t')!.textContent)).toEqual(['Second', 'First']);
    expect(items().every((i) => i.classList.contains('unread'))).toBe(true);
    expect(el.querySelector('.mark-all')).not.toBeNull();
  });

  it('clicking an agent entry marks it read, closes and opens the tab', async () => {
    const { center, open, items, panel, settle, host } = await setup();
    const id = center.add({ kind: 'needs-you', title: 'T', body: '', agentId: 'a1' });
    await open();
    items()[0].querySelector<HTMLButtonElement>('.entry')!.click();
    await settle();
    expect(center.items().find((n) => n.id === id)!.read).toBe(true);
    expect(host.opened).toEqual(['a1']);
    expect(panel()).toBeNull();
  });

  it('clicking a ticket entry opens the ticket, not the tab', async () => {
    const { center, open, items, settle, host } = await setup();
    center.add({ kind: 'done', title: 'T-4 ready', body: '', agentId: 'a1', ticket: { workspaceId: 'w1', ticketId: 4 } });
    await open();
    items()[0].querySelector<HTMLButtonElement>('.entry')!.click();
    await settle();
    expect(host.tickets).toEqual([4]);
    expect(host.opened).toEqual([]);
  });

  it('a ticket entry leads with its workspace name', async () => {
    const { center, open, items } = await setup();
    center.add({ kind: 'needs-you', title: 'T-2 needs you', body: 'x', ticket: { workspaceId: 'w1', ticketId: 2 } });
    center.add({ kind: 'needs-you', title: 'T-3 needs you', body: 'x', ticket: { workspaceId: 'gone', ticketId: 3 } });
    await open();
    const titles = items().map((i) => i.querySelector('.t')!.textContent!.trim());
    expect(titles).toEqual(['T-3 needs you', 'agmen · T-2 needs you']);
  });

  it('clicking an entry without a tab only marks it read', async () => {
    const { center, open, items, panel, settle, host } = await setup();
    center.add({ kind: 'info', title: 'Updated', body: '' });
    await open();
    items()[0].querySelector<HTMLButtonElement>('.entry')!.click();
    await settle();
    expect(center.unread()).toBe(0);
    expect(host.opened).toEqual([]);
    expect(panel()).not.toBeNull();
    expect(items()[0].classList.contains('unread')).toBe(false);
  });

  it('mark all read, remove and clear', async () => {
    const { center, open, items, settle, el } = await setup();
    center.add({ kind: 'done', title: 'A', body: '' });
    center.add({ kind: 'done', title: 'B', body: '' });
    await open();
    el.querySelector<HTMLButtonElement>('.mark-all')!.click();
    await settle();
    expect(center.unread()).toBe(0);
    expect(el.querySelector('.mark-all')).toBeNull();
    items()[0].querySelector<HTMLButtonElement>('.x')!.click();
    await settle();
    expect(items().map((i) => i.querySelector('.t')!.textContent)).toEqual(['A']);
    el.querySelector<HTMLButtonElement>('.clear')!.click();
    await settle();
    expect(center.items()).toEqual([]);
  });

  it('panel text wraps even inside the nowrap title bar', async () => {
    const { open, panel, el } = await setup();
    // The real title bar (.chrome) sets white-space: nowrap, which the panel inherits.
    el.style.whiteSpace = 'nowrap';
    document.body.appendChild(el);
    try {
      await open();
      expect(getComputedStyle(panel()!.querySelector('.empty')!).whiteSpace).toBe('normal');
    } finally {
      el.remove();
    }
  });

  it('Escape and an outside click close it', async () => {
    const { open, panel, settle, el, bell } = await setup();
    await open();
    panel()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(panel()).toBeNull();
    expect(document.activeElement).toBe(bell());
    await open();
    el.querySelector('.outside')!.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    await settle();
    expect(panel()).toBeNull();
  });
});
