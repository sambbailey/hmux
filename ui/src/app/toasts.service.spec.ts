import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentToastEvent } from './api.service';
import { NOTIFICATIONS_KEY, NotificationCenter } from './notifications.service';
import { Toasts } from './toasts.service';

const alert = (title: string, extra: Partial<AgentToastEvent> = {}): AgentToastEvent => ({ agentId: 'a1', title, body: '', kind: 'done', sound: false, ...extra }) as AgentToastEvent;

describe('Toasts', () => {
  let toasts: Toasts;
  let center: NotificationCenter;

  beforeEach(() => {
    localStorage.removeItem(NOTIFICATIONS_KEY);
    vi.useFakeTimers();
    toasts = TestBed.inject(Toasts);
    center = TestBed.inject(NotificationCenter);
  });

  afterEach(() => {
    toasts.clear();
    vi.useRealTimers();
  });

  it('a_notice_shows_for_six_seconds_and_is_recorded', () => {
    toasts.show('Updated');
    expect(toasts.notice()).toBe('Updated');
    expect(center.items().map((n) => n.title)).toEqual(['Updated']);
    vi.advanceTimersByTime(5999);
    expect(toasts.notice()).toBe('Updated');
    vi.advanceTimersByTime(1);
    expect(toasts.notice()).toBeNull();
    expect(center.unread()).toBe(1);
  });

  it('dismissing_a_notice_reads_it', () => {
    toasts.show('Updated');
    toasts.dismissNotice();
    expect(toasts.notice()).toBeNull();
    expect(center.unread()).toBe(0);
  });

  it('only_the_three_newest_agent_toasts_show', () => {
    ['T1', 'T2', 'T3', 'T4'].forEach((t) => toasts.add(alert(t)));
    expect(toasts.agents().map((t) => t.title)).toEqual(['T2', 'T3', 'T4']);
    expect(center.items()).toHaveLength(4);
  });

  it('an_alert_with_no_tab_or_no_toast_goes_to_the_center_only', () => {
    toasts.add(alert('away', { toast: false }));
    toasts.add(alert('no tab', { agentId: undefined }));
    expect(toasts.agents()).toEqual([]);
    expect(center.items()).toHaveLength(2);
  });

  it('a_paused_toast_stays_until_resumed', () => {
    toasts.add(alert('T1'));
    const id = toasts.agents()[0].id;
    toasts.pause(id);
    vi.advanceTimersByTime(60_000);
    expect(toasts.agents()).toHaveLength(1);
    toasts.resume(id);
    vi.advanceTimersByTime(6000);
    expect(toasts.agents()).toEqual([]);
    expect(center.unread()).toBe(1);
  });

  it('reading_a_toast_removes_it_and_marks_it_read', () => {
    toasts.add(alert('T1'));
    toasts.read(toasts.agents()[0]);
    expect(toasts.agents()).toEqual([]);
    expect(center.unread()).toBe(0);
  });
});
