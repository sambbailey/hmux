import { MAX_NOTIFICATIONS, NOTIFICATIONS_KEY, NotificationCenter, NotificationStore, ago } from './notifications.service';

/** An in-memory stand-in for localStorage. */
function mem(init: Record<string, string> = {}): NotificationStore & { data: Record<string, string> } {
  const data = { ...init };
  return {
    data,
    getItem: (k) => data[k] ?? null,
    setItem: (k, v) => {
      data[k] = v;
    },
  };
}

describe('NotificationCenter', () => {
  it('keeps a ticket link across a restart', () => {
    const store = mem();
    new NotificationCenter(store).add({ kind: 'done', title: 'T', body: '', ticket: { workspaceId: 'w1', ticketId: 4 } }, 1);
    expect(new NotificationCenter(store).items()[0].ticket).toEqual({ workspaceId: 'w1', ticketId: 4 });
  });

  const n = (title: string, agentId?: string) => ({ kind: 'done' as const, title, body: '', agentId });

  it('keeps entries newest first, all unread', () => {
    const c = new NotificationCenter(mem());
    c.add(n('a'), 1);
    c.add(n('b'), 2);
    expect(c.items().map((x) => x.title)).toEqual(['b', 'a']);
    expect(c.unread()).toBe(2);
    expect(c.items()[0].at).toBe(2);
  });

  it('marks one or all read', () => {
    const c = new NotificationCenter(mem());
    const a = c.add(n('a'));
    c.add(n('b'));
    c.markRead(a);
    expect(c.unread()).toBe(1);
    expect(c.items().find((x) => x.id === a)!.read).toBe(true);
    c.markAllRead();
    expect(c.unread()).toBe(0);
  });

  it('leaves the list untouched when nothing changes', () => {
    const c = new NotificationCenter(mem());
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
    const c = new NotificationCenter(mem());
    const a = c.add(n('a'));
    c.add(n('b'));
    c.remove(a);
    expect(c.items().map((x) => x.title)).toEqual(['b']);
    c.clear();
    expect(c.items()).toEqual([]);
    expect(c.unread()).toBe(0);
  });

  it('caps the list, dropping the oldest', () => {
    const c = new NotificationCenter(mem());
    for (let i = 0; i < MAX_NOTIFICATIONS + 5; i++) c.add(n(`t${i}`));
    expect(c.items().length).toBe(MAX_NOTIFICATIONS);
    expect(c.items()[0].title).toBe(`t${MAX_NOTIFICATIONS + 4}`);
    expect(c.items().at(-1)!.title).toBe('t5');
  });

  it('reads a tab\'s entries, keeping them in the list', () => {
    const c = new NotificationCenter(mem());
    c.add(n('a', 'a1'));
    c.add(n('b', 'a2'));
    c.markAgentRead('a1');
    expect(c.items().map((x) => [x.title, x.read])).toEqual([['b', false], ['a', true]]);
    expect(c.unread()).toBe(1);
  });

  it('reads a ticket\'s entries only', () => {
    const c = new NotificationCenter(mem());
    c.add({ kind: 'done', title: 't4', body: '', ticket: { workspaceId: 'w1', ticketId: 4 } });
    c.add({ kind: 'done', title: 't5', body: '', ticket: { workspaceId: 'w1', ticketId: 5 } });
    c.add({ kind: 'done', title: 'other', body: '', ticket: { workspaceId: 'w2', ticketId: 4 } });
    c.markTicketRead('w1', 4);
    expect(c.items().map((x) => [x.title, x.read])).toEqual([['other', false], ['t5', false], ['t4', true]]);
  });

  it('forgets a closed tab but keeps its entries', () => {
    const c = new NotificationCenter(mem());
    c.add(n('a', 'a1'));
    c.add(n('b', 'a2'));
    c.forgetAgent('a1');
    expect(c.items().map((x) => x.agentId)).toEqual(['a2', undefined]);
  });
});

describe('NotificationCenter persistence', () => {
  const n = (title: string, agentId?: string) => ({ kind: 'needs-you' as const, title, body: 'b', agentId });

  it('survives a restart with read state, order and ids', () => {
    const store = mem();
    const c = new NotificationCenter(store);
    const a = c.add(n('a', 'a1'), 1);
    c.add(n('b'), 2);
    c.markRead(a);

    const again = new NotificationCenter(store);
    expect(again.items()).toEqual(c.items());
    expect(again.unread()).toBe(1);
    // New ids don't collide with saved ones.
    const next = again.add(n('c'), 3);
    expect(again.items().map((x) => x.id)).toEqual([next, 2, 1]);
  });

  it('saves every change: read, remove, clear, forget', () => {
    const store = mem();
    const c = new NotificationCenter(store);
    const saved = () => JSON.parse(store.data[NOTIFICATIONS_KEY]) as { title: string; read: boolean; agentId?: string }[];
    const a = c.add(n('a', 'a1'));
    c.add(n('b', 'a2'));
    c.markAllRead();
    expect(saved().map((x) => x.read)).toEqual([true, true]);
    c.forgetAgent('a2');
    expect(saved().map((x) => x.agentId)).toEqual([undefined, 'a1']);
    c.remove(a);
    expect(saved().map((x) => x.title)).toEqual(['b']);
    c.clear();
    expect(saved()).toEqual([]);
  });

  it('keepAgents drops links to tabs that no longer exist, keeping the entries', () => {
    const store = mem();
    const c = new NotificationCenter(store);
    c.add(n('a', 'gone'));
    c.add(n('b', 'live'));
    c.add(n('c'));
    const again = new NotificationCenter(store);
    again.keepAgents(new Set(['live']));
    expect(again.items().map((x) => [x.title, x.agentId])).toEqual([
      ['c', undefined],
      ['b', 'live'],
      ['a', undefined],
    ]);
    expect('agentId' in again.items()[2]).toBe(false);
    expect(new NotificationCenter(store).items()[2].agentId).toBeUndefined();
    // Nothing to drop: list untouched.
    const before = again.items();
    again.keepAgents(new Set(['live']));
    expect(again.items()).toBe(before);
  });

  it('ignores corrupt or malformed saved data', () => {
    expect(new NotificationCenter(mem({ [NOTIFICATIONS_KEY]: '{nope' })).items()).toEqual([]);
    expect(new NotificationCenter(mem({ [NOTIFICATIONS_KEY]: '{"a":1}' })).items()).toEqual([]);
    const good = { id: 4, kind: 'done', title: 't', body: '', at: 9, read: true, agentId: 'x' };
    const c = new NotificationCenter(
      mem({ [NOTIFICATIONS_KEY]: JSON.stringify([good, { id: 'x' }, null, { ...good, id: 5, kind: 'weird' }]) }),
    );
    expect(c.items()).toEqual([good]);
  });

  it('keeps working when storage throws', () => {
    const c = new NotificationCenter({
      getItem: () => {
        throw new Error('denied');
      },
      setItem: () => {
        throw new Error('full');
      },
    });
    c.add(n('a'));
    expect(c.items().length).toBe(1);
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
