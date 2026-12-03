import { MAX_NOTIFICATIONS, NotificationCenter, ago } from './notifications.service';

describe('NotificationCenter', () => {
  const n = (title: string, agentId?: string) => ({ kind: 'done' as const, title, body: '', agentId });

  it('keeps entries newest first, all unread', () => {
    const c = new NotificationCenter();
    c.add(n('a'), 1);
    c.add(n('b'), 2);
    expect(c.items().map((x) => x.title)).toEqual(['b', 'a']);
    expect(c.unread()).toBe(2);
    expect(c.items()[0].at).toBe(2);
  });

  it('marks one or all read', () => {
    const c = new NotificationCenter();
    const a = c.add(n('a'));
    c.add(n('b'));
    c.markRead(a);
    expect(c.unread()).toBe(1);
    expect(c.items().find((x) => x.id === a)!.read).toBe(true);
    c.markAllRead();
    expect(c.unread()).toBe(0);
  });

  it('leaves the list untouched when nothing changes', () => {
    const c = new NotificationCenter();
    const a = c.add(n('a'));
    c.markRead(a);
    const before = c.items();
    c.markRead(a);
    c.markRead(999);
    c.markAllRead();
    c.forgetAgent('x');
    expect(c.items()).toBe(before);
  });

  it('removes and clears', () => {
    const c = new NotificationCenter();
    const a = c.add(n('a'));
    c.add(n('b'));
    c.remove(a);
    expect(c.items().map((x) => x.title)).toEqual(['b']);
    c.clear();
    expect(c.items()).toEqual([]);
    expect(c.unread()).toBe(0);
  });

  it('caps the list, dropping the oldest', () => {
    const c = new NotificationCenter();
    for (let i = 0; i < MAX_NOTIFICATIONS + 5; i++) c.add(n(`t${i}`));
    expect(c.items().length).toBe(MAX_NOTIFICATIONS);
    expect(c.items()[0].title).toBe(`t${MAX_NOTIFICATIONS + 4}`);
    expect(c.items().at(-1)!.title).toBe('t5');
  });

  it('forgets a closed tab but keeps its entries', () => {
    const c = new NotificationCenter();
    c.add(n('a', 'a1'));
    c.add(n('b', 'a2'));
    c.forgetAgent('a1');
    expect(c.items().map((x) => x.agentId)).toEqual(['a2', undefined]);
  });
});

describe('ago', () => {
  it('shows a short relative time', () => {
    expect(ago(0, 59_000)).toBe('now');
    expect(ago(0, 5 * 60_000)).toBe('5m');
    expect(ago(0, 3 * 3_600_000)).toBe('3h');
    expect(ago(0, 2 * 86_400_000)).toBe('2d');
    expect(ago(10, 0)).toBe('now');
  });
});
