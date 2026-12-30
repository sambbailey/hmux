import { vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn(async (..._a: unknown[]): Promise<unknown> => undefined));
vi.mock('@tauri-apps/api/core', () => ({ invoke, Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

import { TestBed } from '@angular/core/testing';
import { BehaviorSubject, Subject } from 'rxjs';
import type { ConnState } from './transport';

// Imported after the mocks with a fresh module cache: in a full run another
// spec may already have loaded remotes.service against the real Tauri modules.
let RoutingTransport: typeof import('./transport-routing').RoutingTransport;
let REMOTE_LINK: typeof import('./remotes.service').REMOTE_LINK;
let RemotesService: typeof import('./remotes.service').RemotesService;
let ClaudeHere: typeof import('./claude-here.service').ClaudeHere;
beforeAll(async () => {
  vi.resetModules();
  ({ RoutingTransport } = await import('./transport-routing'));
  ({ REMOTE_LINK, RemotesService } = await import('./remotes.service'));
  ({ ClaudeHere } = await import('./claude-here.service'));
});

class FakeLink {
  state = new BehaviorSubject<ConnState>('reconnecting');
  state$ = this.state;
  resync$ = new Subject<void>();
  failure: string | null = null;
  connected = false;
  closed = false;
  connect() {
    this.connected = true;
  }
  close() {
    this.closed = true;
  }
  active: boolean[] = [];
  setActive(active: boolean) {
    this.active.push(active);
  }
  calls: [string, unknown][] = [];
  answer: (method: string) => unknown = () => undefined;
  listeners = new Map<string, (d: unknown) => void>();
  async call<T>(method: string, args?: object): Promise<T> {
    this.calls.push([method, args]);
    return (await this.answer(method)) as T;
  }
  async on<T>(event: string, cb: (d: T) => void) {
    this.listeners.set(event, cb as (d: unknown) => void);
    return () => {};
  }
  async openPty() {
    return { gen: 1, write: async () => {}, resize: async () => {}, close: async () => {} };
  }
}

const box = { id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 };

function setup() {
  const links: FakeLink[] = [];
  const ports: [number, string][] = [];
  const local = new FakeLink();
  TestBed.configureTestingModule({
    providers: [
      { provide: RoutingTransport, useValue: new RoutingTransport(local as never) },
      {
        provide: REMOTE_LINK,
        useValue: (port: number, token: string) => {
          ports.push([port, token]);
          const l = new FakeLink();
          links.push(l);
          return l;
        },
      },
    ],
  });
  return { svc: TestBed.inject(RemotesService), router: TestBed.inject(RoutingTransport), links, ports, local, here: TestBed.inject(ClaudeHere) };
}

describe('RemotesService', () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      return undefined;
    });
  });

  it('init loads the list and connects each remote through its tunnel port', async () => {
    const { svc, links, ports } = setup();
    await svc.init();
    expect(svc.remotes()).toEqual([box]);
    expect(ports).toEqual([[5555, 'tok']]);
    expect(links[0].connected).toBe(true);
    expect(svc.status()['r1']).toEqual({ state: 'reconnecting' });
    links[0].state.next('connected');
    expect(svc.status()['r1']).toEqual({ state: 'connected' });
  });

  it('the first connection asks the app to refetch, once', async () => {
    const { svc, router, links } = setup();
    const resync = vi.fn();
    router.resync$.subscribe(resync);
    await svc.init();
    links[0].state.next('connected');
    links[0].state.next('reconnecting');
    links[0].state.next('connected');
    expect(resync).toHaveBeenCalledTimes(1);
  });

  const tick = () => new Promise((r) => setTimeout(r));
  const compactions = (l: FakeLink) => l.calls.filter(([m]) => m === 'set_compaction').map(([, a]) => a);

  it('a remote gets the context window settings on each connect and each change', async () => {
    const { svc, links, local, here } = setup();
    let mine: Record<string, unknown> = { autoCompact: true, autoCompactThreshold: 75, contextWindow: 200000, claudeArgs: '--mine' };
    local.answer = (m) => (m === 'get_settings' ? mine : undefined);
    await svc.init();
    here.install.set({ id: 'mac-1', name: 'Mac' });
    links[0].state.next('connected');
    await tick();
    const first = { appId: 'mac-1', autoCompact: true, autoCompactThreshold: 75, contextWindow: 200000 };
    expect(compactions(links[0])).toEqual([first]);

    mine = { autoCompact: false, autoCompactThreshold: 90 };
    local.listeners.get('settings-changed')!(mine);
    await tick();
    const next = { appId: 'mac-1', autoCompact: false, autoCompactThreshold: 90, contextWindow: null };
    expect(compactions(links[0])).toEqual([first, next]);

    links[0].state.next('reconnecting');
    links[0].state.next('connected');
    await tick();
    expect(compactions(links[0])).toEqual([first, next, next]);
  });

  it('settings that cannot be read are not sent, and a server too old to take them is left', async () => {
    const { svc, links, local, here } = setup();
    local.answer = (m) => {
      if (m === 'get_settings') throw 'not ready';
    };
    await svc.init();
    here.install.set({ id: 'mac-1', name: 'Mac' });
    links[0].state.next('connected');
    await tick();
    expect(compactions(links[0])).toEqual([]);

    links[0].answer = (m) => {
      if (m === 'set_compaction') throw 'no such method: set_compaction';
    };
    local.listeners.get('settings-changed')!({ autoCompact: true, autoCompactThreshold: 90 });
    await tick();
    expect(compactions(links[0]).length).toBe(1);
  });

  it('tells a remote when this window comes to the front or leaves it', async () => {
    const front = vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    const { svc, links, here } = setup();
    await svc.init();
    here.install.set({ id: 'mac-1', name: 'Mac' });
    links[0].state.next('connected');
    expect(links[0].active).toEqual([]); // the remote's own window may be in front
    front.mockReturnValue(true);
    links[0].state.next('reconnecting');
    links[0].state.next('connected');
    window.dispatchEvent(new Event('blur'));
    window.dispatchEvent(new Event('focus'));
    expect(links[0].active).toEqual([true, false, true]);
    here.install.set(null); // a phone
    window.dispatchEvent(new Event('blur'));
    expect(links[0].active.length).toBe(3);
    front.mockRestore();
  });

  it('a failed tunnel or missing token shows on that remote only', async () => {
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      throw 'this remote\'s token is missing from the keychain';
    });
    const { svc, links } = setup();
    await svc.init();
    expect(svc.status()['r1']).toEqual({ state: 'offline', error: "this remote's token is missing from the keychain" });
    expect(links.length).toBe(0);
  });

  it('a refused handshake surfaces the daemon\'s message', async () => {
    const { svc, links } = setup();
    await svc.init();
    links[0].failure = 'daemon speaks protocol 2';
    links[0].state.next('offline');
    expect(svc.status()['r1']).toEqual({ state: 'offline', error: 'daemon speaks protocol 2' });
  });

  it('add sends the token to the backend and connects; remove closes the link and forgets it', async () => {
    const { svc, links } = setup();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remote_add') return box;
      if (cmd === 'remote_connect') return { port: 6000, token: 't' };
      return undefined;
    });
    await svc.add({ name: 'Box', sshHost: 'box', daemonPort: 7777 }, 's3cret');
    expect(invoke).toHaveBeenCalledWith('remote_add', { input: { name: 'Box', sshHost: 'box', daemonPort: 7777 }, token: 's3cret' });
    await vi.waitFor(() => expect(links.length).toBe(1));
    await svc.remove('r1');
    expect(invoke).toHaveBeenCalledWith('remote_remove', { id: 'r1' });
    expect(links[0].closed).toBe(true);
    expect(svc.remotes()).toEqual([]);
    expect(svc.status()['r1']).toBeUndefined();
  });

  it('update with no new token keeps the stored one and reconnects', async () => {
    const { svc, links } = setup();
    await svc.init();
    invoke.mockImplementation(async (cmd: unknown) => (cmd === 'remote_update' ? { ...box, sshHost: 'box2' } : cmd === 'remote_connect' ? { port: 1, token: 't' } : undefined));
    await svc.update('r1', { name: 'Box', sshHost: 'box2', daemonPort: 7777 });
    expect(invoke).toHaveBeenCalledWith('remote_update', { id: 'r1', input: { name: 'Box', sshHost: 'box2', daemonPort: 7777 }, token: null });
    expect(links[0].closed).toBe(true);
    await vi.waitFor(() => expect(links.length).toBe(2));
  });
});

const me = { id: 'app-1', name: 'Studio' };
const waiting = (agentId: string) => ({ agentId, root: '/srv', dir: '/d', hook: '/h', mcpEnv: { HMUX_MCP_TOKEN: 's' }, projectRules: '' });

describe('RemotesService: Claude run on this Mac', () => {
  let remote: { id: string; claudeHere: boolean };
  let startFails: string | null;
  beforeEach(() => {
    remote = { ...box, claudeHere: true };
    startFails = null;
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'app_install_id') return me;
      if (cmd === 'remotes_list') return [remote];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      if (cmd === 'remote_claude_start' && startFails) throw startFails;
      return undefined;
    });
  });

  const starts = () => invoke.mock.calls.filter((c) => c[0] === 'remote_claude_start').map((c) => c[1]);
  const tick = () => new Promise((r) => setTimeout(r));

  /** A connected remote with workspace w9, whose `claude_wanted` lists `list`. */
  async function connected(list: ReturnType<typeof waiting>[] = [], wanted?: () => unknown) {
    const t = setup();
    await t.svc.init();
    const link = t.links[0];
    link.answer = (m) => {
      if (m === 'claude_wanted') return wanted ? wanted() : list;
      if (m === 'get_state') return { workspaces: [{ id: 'w9', agents: [] }] };
      if (m === 'create_agent') return { id: 'a9' };
      return undefined;
    };
    t.local.answer = (m) => (m === 'get_state' ? { workspaces: [{ id: 'w1', agents: [] }] } : { id: 'a1' });
    link.state.next('connected');
    await tick();
    await t.router.call('get_state');
    return { ...t, link };
  }
  const created = (link: FakeLink) => link.calls.filter((c) => c[0] === 'create_agent').map((c) => c[1]);

  it('create_agent for a Claude chat on a claudeHere remote sends runOn', async () => {
    const { svc, router, link } = await connected();
    expect(svc.claudeHere('r1')).toBe(true);
    expect(svc.supportsClaudeHere()).toEqual({ r1: true });
    await router.call('create_agent', { workspaceId: 'w9', kind: 'acp' });
    await router.call('create_agent', { workspaceId: 'w9', kind: 'acp', acpAgent: 'claude' });
    expect(created(link)).toEqual([
      { workspaceId: 'w9', kind: 'acp', runOn: { appId: 'app-1', name: 'Studio' } },
      { workspaceId: 'w9', kind: 'acp', acpAgent: 'claude', runOn: { appId: 'app-1', name: 'Studio' } },
    ]);
  });

  it('Codex, Claude Code and local tabs send none', async () => {
    const { router, link, local } = await connected();
    const others = [{ kind: 'acp', acpAgent: 'codex' }, { kind: 'acp', acpAgent: 'grok' }, { kind: 'claude' }, { kind: 'shell' }];
    for (const o of others) await router.call('create_agent', { workspaceId: 'w9', ...o });
    await router.call('create_agent', { workspaceId: 'w1', kind: 'acp' });
    expect(created(link)).toEqual(others.map((o) => ({ workspaceId: 'w9', ...o })));
    expect(created(local)).toEqual([{ workspaceId: 'w1', kind: 'acp' }]);
  });

  it('a remote with claudeHere off sends none', async () => {
    remote.claudeHere = false;
    const { svc, router, link } = await connected();
    expect(svc.claudeHere('r1')).toBe(false);
    await router.call('create_agent', { workspaceId: 'w9', kind: 'acp' });
    expect(created(link)).toEqual([{ workspaceId: 'w9', kind: 'acp' }]);
  });

  it('claude-wanted for this app starts it, for another app does not', async () => {
    const list: ReturnType<typeof waiting>[] = [];
    const { link } = await connected(list);
    list.push(waiting('a1'), waiting('a2'));
    link.listeners.get('claude-wanted')!({ appId: 'other', agentId: 'a1' });
    await tick();
    expect(starts()).toEqual([]);
    link.listeners.get('claude-wanted')!({ appId: 'app-1', agentId: 'a2' });
    await tick();
    expect(link.calls.at(-1)).toEqual(['claude_wanted', { appId: 'app-1' }]);
    expect(starts()).toEqual([{ id: 'r1', wanted: waiting('a2') }]);
  });

  it('a tab that has joined meanwhile is not started', async () => {
    const { link } = await connected([]);
    link.listeners.get('claude-wanted')!({ appId: 'app-1', agentId: 'a1' });
    await tick();
    expect(starts()).toEqual([]);
  });

  it('a reconnect asks claude_wanted and starts what waits', async () => {
    const list: ReturnType<typeof waiting>[] = [];
    const { link } = await connected(list);
    list.push(waiting('a1'), waiting('a2'));
    link.state.next('reconnecting');
    link.state.next('connected');
    await tick();
    expect(starts()).toEqual([{ id: 'r1', wanted: waiting('a1') }, { id: 'r1', wanted: waiting('a2') }]);
  });

  it('a reconnect asks once, after the link has subscribed again', async () => {
    const { link } = await connected();
    const asked = () => link.calls.filter((c) => c[0] === 'claude_wanted').length;
    const before = asked();
    // As WsTransport does it: the state, then its subscribe, then the resync.
    link.state.next('connected');
    expect(asked()).toBe(before);
    link.resync$.next();
    await tick();
    expect(asked()).toBe(before + 1);
  });

  it.each([null, undefined, 'x', { agentId: 'a1' }, [null], ['a1']])('an odd claude_wanted answer (%o) is nothing waiting', async (odd) => {
    const { link } = await connected([], () => odd);
    link.listeners.get('claude-wanted')!({ appId: 'app-1', agentId: 'a1' });
    link.listeners.get('claude-wanted')!(null);
    await tick();
    expect(starts()).toEqual([]);
  });

  it.each(['ready', 'running'])('a tab that is %s again forgets its failure', async (type) => {
    const { link, here } = await connected();
    here.fail('a1', { reason: 'crashed', detail: 'boom' });
    link.listeners.get('acp-state')!({ agentId: 'a1', state: { type: 'waiting_for_app', name: 'Studio' } });
    expect(here.failures()['a1']).toBeDefined();
    link.listeners.get('acp-state')!({ agentId: 'a1', state: { type } });
    expect(here.failures()['a1']).toBeUndefined();
  });

  it("a remote's own remote-claude-ended is not heard", async () => {
    const { local, link } = await connected();
    expect(local.listeners.has('remote-claude-ended')).toBe(true);
    expect(link.listeners.has('remote-claude-ended')).toBe(false);
  });

  it('an old remote that does not know claude_wanted is unsupported, and tabs open without runOn', async () => {
    const { svc, router, link } = await connected([], () => Promise.reject('no such method: claude_wanted'));
    expect(svc.supportsClaudeHere()).toEqual({ r1: false });
    await router.call('create_agent', { workspaceId: 'w9', kind: 'acp' });
    expect(created(link)).toEqual([{ workspaceId: 'w9', kind: 'acp' }]);
  });

  describe('a chat made before the remote said whether it can', () => {
    /** Connected, with w9 known, while the first answer is still out. */
    async function early() {
      const waits: { ok: (v: unknown) => void; no: (e: unknown) => void }[] = [];
      const t = await connected([], () => new Promise((ok, no) => waits.push({ ok, no })));
      expect(t.svc.supportsClaudeHere()).toEqual({});
      const made = t.router.call('create_agent', { workspaceId: 'w9', kind: 'acp' });
      made.catch(() => {});
      await tick();
      expect(created(t.link)).toEqual([]);
      return { ...t, made, waits };
    }

    it('waits for the answer and follows it', async () => {
      const yes = await early();
      yes.waits.forEach((w) => w.ok([]));
      await yes.made;
      expect(created(yes.link)).toEqual([{ workspaceId: 'w9', kind: 'acp', runOn: { appId: 'app-1', name: 'Studio' } }]);
    });

    it('opens on the remote when it is too old to', async () => {
      const no = await early();
      no.waits.forEach((w) => w.no('no such method: claude_wanted'));
      await no.made;
      expect(created(no.link)).toEqual([{ workspaceId: 'w9', kind: 'acp' }]);
    });

    it('is not made when that stays unknown', async () => {
      const lost = await early();
      lost.waits.forEach((w) => w.no('not connected'));
      await expect(lost.made).rejects.toContain("Couldn't check whether Box can run Claude on this Mac");
      expect(created(lost.link)).toEqual([]);
    });

    it('is not made when no answer comes in 10 seconds', async () => {
      const t = await connected([], () => new Promise(() => {}));
      vi.useFakeTimers();
      try {
        const made = t.router.call('create_agent', { workspaceId: 'w9', kind: 'acp' });
        const refused = expect(made).rejects.toContain("Couldn't check whether Box");
        await vi.advanceTimersByTimeAsync(10_000);
        await refused;
        expect(created(t.link)).toEqual([]);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it('a network error leaves support unknown', async () => {
    const { svc } = await connected([], () => Promise.reject('not connected'));
    expect(svc.supportsClaudeHere()).toEqual({});
    expect(svc.claudeHere('r1')).toBe(false);
  });

  it('a failed start is kept for its tab and not tried again', async () => {
    startFails = 'no such remote';
    const list: ReturnType<typeof waiting>[] = [];
    const { link, here } = await connected(list);
    list.push(waiting('a1'));
    link.listeners.get('claude-wanted')!({ appId: 'app-1', agentId: 'a1' });
    await tick();
    await tick();
    expect(starts().length).toBe(1);
    expect(here.failures()['a1']).toEqual({ reason: 'start', detail: 'no such remote' });
  });

  it('a crash tells the remote the reason only and shows the detail here', async () => {
    const { local, link, here } = await connected();
    const ended = { remoteId: 'r1', agentId: 'a1', reason: 'crashed', detail: 'secret path' };
    local.listeners.get('remote-claude-ended')!(ended);
    local.listeners.get('remote-claude-ended')!(ended);
    await tick();
    expect(link.calls.filter((c) => c[0] === 'claude_here_failed')[0]).toEqual(['claude_here_failed', { agentId: 'a1', reason: 'crashed' }]);
    expect(here.failures()['a1']).toEqual({ reason: 'crashed', detail: 'secret path' });
  });

  it('a lost link is not reported to the remote', async () => {
    const { local, link, here } = await connected();
    local.listeners.get('remote-claude-ended')!({ remoteId: 'r1', agentId: 'a1', reason: 'link_lost' });
    await tick();
    expect(link.calls.map((c) => c[0])).not.toContain('claude_here_failed');
    expect(here.failures()['a1']).toEqual({ reason: 'link_lost', detail: undefined });
  });
});

describe('RemotesService: an account change on this Mac', () => {
  const nas = { id: 'r2', name: 'Nas', sshHost: 'nas', daemonPort: 7777 };
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'app_install_id') return me;
      if (cmd === 'remotes_list') return [box, nas];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      return undefined;
    });
  });

  const reloads = (l: FakeLink) => l.calls.filter((c) => c[0] === 'claude_here_reload').map((c) => c[1]);

  async function two() {
    const t = setup();
    await t.svc.init();
    t.links.forEach((l) => l.state.next('connected'));
    return t;
  }

  it("an account change here reloads this Mac's tabs on every connected remote", async () => {
    const { links, local } = await two();
    local.listeners.get('claude-account-changed')!(null);
    expect(links.map(reloads)).toEqual([[{ appId: 'app-1' }], [{ appId: 'app-1' }]]);
  });

  it('an account change on a remote does not', async () => {
    const { links } = await two();
    links.forEach((l) => l.listeners.get('claude-account-changed')?.(null));
    expect(links.map(reloads)).toEqual([[], []]);
  });

  it('a remote that does not know the command is ignored', async () => {
    const { links, local } = await two();
    links[0].answer = () => Promise.reject('no such method: claude_here_reload');
    local.listeners.get('claude-account-changed')!(null);
    await new Promise((r) => setTimeout(r));
    expect(links.map((l) => reloads(l).length)).toEqual([1, 1]);
  });
});

describe('RemotesService: an account change while a remote is away', () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'app_install_id') return me;
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      return undefined;
    });
  });

  const tick = () => new Promise((r) => setTimeout(r));
  const rounds = (l: FakeLink) => l.calls.map((c) => c[0]).filter((m) => m.startsWith('claude_'));

  /** A connected remote; `reload` answers `claude_here_reload`. */
  async function remote(reload: () => unknown = () => undefined) {
    const t = setup();
    await t.svc.init();
    const link = t.links[0];
    const answer = { reload };
    link.answer = (m) => (m === 'claude_here_reload' ? answer.reload() : []);
    const connect = async () => {
      link.state.next('reconnecting');
      link.state.next('connected');
      await tick();
      await tick();
    };
    await connect();
    link.calls = [];
    const change = async () => {
      t.local.listeners.get('claude-account-changed')!(null);
      await tick();
    };
    return { ...t, link, answer, connect, change };
  }

  it('a plain reconnect reloads nothing', async () => {
    const { link, connect } = await remote();
    await connect();
    expect(rounds(link)).toEqual(['claude_wanted']);
  });

  it('a change the remote did not hear is sent on the next connect, before asking what waits', async () => {
    const { link, answer, connect, change } = await remote(() => Promise.reject('not connected'));
    await change();
    answer.reload = () => undefined;
    link.calls = [];
    await connect();
    expect(link.calls.filter((c) => c[0].startsWith('claude_'))).toEqual([
      ['claude_here_reload', { appId: 'app-1' }],
      ['claude_wanted', { appId: 'app-1' }],
    ]);
    link.calls = [];
    await connect();
    expect(rounds(link)).toEqual(['claude_wanted']);
  });

  it.each([
    ['answered', () => undefined],
    ['unknown to the remote', () => Promise.reject('no such method: claude_here_reload')],
  ])('a change %s is not sent again', async (_, reload) => {
    const { link, connect, change } = await remote(reload);
    await change();
    link.calls = [];
    await connect();
    expect(rounds(link)).toEqual(['claude_wanted']);
  });

  it('a change while the tunnel was not up yet is sent once it connects', async () => {
    let up!: (c: unknown) => void;
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'app_install_id') return me;
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return new Promise((r) => (up = r));
      return undefined;
    });
    const { svc, local, links } = setup();
    const done = svc.init();
    await tick();
    local.listeners.get('claude-account-changed')!(null);
    up({ port: 5555, token: 'tok' });
    await done;
    links[0].state.next('connected');
    await tick();
    expect(rounds(links[0])[0]).toBe('claude_here_reload');
  });

  it('an answer to an earlier change does not settle a later one', async () => {
    let answerFirst!: () => void;
    const { link, answer, connect, change } = await remote(() => new Promise<void>((r) => (answerFirst = r)));
    await change();
    answer.reload = () => Promise.reject('not connected');
    await change();
    answerFirst();
    await tick();
    answer.reload = () => undefined;
    link.calls = [];
    await connect();
    expect(rounds(link)).toEqual(['claude_here_reload', 'claude_wanted']);
  });
});

describe('RemotesService.sshHosts', () => {
  it('lists the ssh config hosts, and none where there is no app', async () => {
    const { svc } = setup();
    invoke.mockImplementation(async (cmd: unknown) => (cmd === 'ssh_config_hosts' ? ['box', 'nas'] : undefined));
    expect(await svc.sshHosts()).toEqual(['box', 'nas']);
    invoke.mockRejectedValue('no such command');
    expect(await svc.sshHosts()).toEqual([]);
    invoke.mockImplementation(async () => undefined);
    expect(await svc.sshHosts()).toEqual([]);
  });
});

describe('RemotesService: editing a remote', () => {
  const plain = { name: 'Box', sshHost: 'box', daemonPort: 7777 };
  let saved: Record<string, unknown>;
  beforeEach(() => {
    saved = { ...box, claudeHere: true };
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown, args: unknown) => {
      if (cmd === 'app_install_id') return me;
      if (cmd === 'remotes_list') return [saved];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      if (cmd === 'remote_add') return box;
      if (cmd === 'remote_update') return (saved = { ...saved, ...(args as { input: object }).input });
      return undefined;
    });
  });

  const tick = () => new Promise((r) => setTimeout(r));

  async function up() {
    const t = setup();
    await t.svc.init();
    t.links[0].answer = () => [];
    t.links[0].state.next('connected');
    await tick();
    return t;
  }

  it.each<[string, object]>([
    ['no change', plain],
    ['a rename', { ...plain, name: 'Renamed' }],
    ['Claude here off', { ...plain, claudeHere: false }],
    ['Claude here on', { ...plain, claudeHere: true }],
  ])('%s keeps the link', async (_, input) => {
    const { svc, links } = await up();
    await svc.update('r1', input as never);
    await tick();
    expect(links.length).toBe(1);
    expect(links[0].closed).toBe(false);
    expect(svc.status()['r1']).toEqual({ state: 'connected' });
    expect(svc.remotes()).toEqual([saved]);
  });

  it.each<[string, object, string | undefined]>([
    ['host', { ...plain, sshHost: 'box2' }, undefined],
    ['user', { ...plain, sshUser: 'me' }, undefined],
    ['port', { ...plain, daemonPort: 7778 }, undefined],
    ['token', plain, 'new'],
  ])('a new %s reconnects', async (_, input, token) => {
    const { svc, links } = await up();
    await svc.update('r1', input as never, token);
    await tick();
    expect(links[0].closed).toBe(true);
    expect(links.length).toBe(2);
  });

  it('turning Claude here on starts the tabs that wait', async () => {
    saved['claudeHere'] = false;
    const { svc, links } = await up();
    links[0].answer = () => [waiting('a1')];
    await svc.update('r1', { ...plain, claudeHere: true } as never);
    await tick();
    expect(invoke).toHaveBeenCalledWith('remote_claude_start', { id: 'r1', wanted: waiting('a1') });
  });

  it('save and connect keeps a link that works, and makes a new one for a remote that is offline', async () => {
    const { svc, links } = await up();
    await svc.update('r1', plain);
    expect(await svc.test('r1')).toBeNull();
    expect(links.length).toBe(1);
    links[0].state.next('offline');
    await svc.update('r1', plain);
    expect(await svc.test('r1')).toBeNull();
    expect(links[0].closed).toBe(true);
    expect(links.length).toBe(2);
  });

  it('a removed remote is owed nothing', async () => {
    const { svc, links, local } = await up();
    links[0].answer = () => Promise.reject('not connected');
    local.listeners.get('claude-account-changed')!(null);
    await tick();
    await svc.remove('r1');
    await svc.add(plain, 't');
    await tick();
    links[1].state.next('connected');
    await tick();
    expect(links[1].calls.map((c) => c[0])).not.toContain('claude_here_reload');
  });

  it('choosing where Claude runs changes nothing else, also when this window is behind', async () => {
    const { svc } = await up();
    saved = { ...saved, name: 'Renamed elsewhere', sshUser: 'me' };
    await svc.setClaudeHere('r1', false);
    expect(invoke).toHaveBeenCalledWith('remote_update', {
      id: 'r1',
      input: { name: 'Renamed elsewhere', sshHost: 'box', sshUser: 'me', daemonPort: 7777, claudeHere: false },
      token: null,
    });
    expect(svc.remotes()[0].name).toBe('Renamed elsewhere');
  });

  it('choosing it for a remote removed elsewhere says so and saves nothing', async () => {
    const { svc } = await up();
    invoke.mockImplementation(async (cmd: unknown) => (cmd === 'remotes_list' ? [] : undefined));
    await expect(svc.setClaudeHere('r1', false)).rejects.toThrow('it was removed from hmux in another window');
    expect(invoke.mock.calls.some((c) => c[0] === 'remote_update')).toBe(false);
  });

  it('a test that gets no answer says so after 10 seconds and keeps the link', async () => {
    const { svc, links } = await up();
    links[0].answer = () => new Promise(() => {});
    vi.useFakeTimers();
    try {
      const said = vi.fn();
      void svc.test('r1').then(said);
      await vi.advanceTimersByTimeAsync(9_900);
      expect(said).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(200);
      expect(said).toHaveBeenCalledWith("Box didn't answer within 10 seconds");
    } finally {
      vi.useRealTimers();
    }
    expect(links.length).toBe(1);
    expect(links[0].closed).toBe(false);
    expect(svc.status()['r1']).toEqual({ state: 'connected' });
  });
});

describe('RemotesService: bad and late answers', () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      if (cmd === 'app_install_id') return { id: 'mac-1', name: 'Mac' };
      return undefined;
    });
  });

  it("a remote's malformed event is ignored", async () => {
    const { svc, links, here } = setup();
    await svc.init();
    here.fail('a1', { reason: 'crashed' });
    for (const bad of [null, undefined, 'x', {}, { agentId: 'a1' }, { agentId: 'a1', state: null }]) {
      expect(() => links[0].listeners.get('acp-state')!(bad)).not.toThrow();
      expect(() => links[0].listeners.get('claude-wanted')!(bad)).not.toThrow();
    }
    expect(here.failures()['a1']).toBeDefined();
  });

  it('an edit the app says dropped the connection makes a new link, whatever this window had', async () => {
    const { svc, links } = setup();
    await svc.init();
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remote_update') return { ...box, dropped: true };
      if (cmd === 'remote_connect') return { port: 6666, token: 'tok' };
      return undefined;
    });
    const saved = await svc.update('r1', { name: 'Box', sshHost: 'box', daemonPort: 7777 });
    expect(saved).toEqual(box);
    expect(svc.remotes()).toEqual([box]);
    expect(links.length).toBe(2);
    expect(links[0].closed).toBe(true);
  });

  it('a connect overtaken by a newer one installs nothing', async () => {
    const answers: { resolve: (c: unknown) => void; reject: (e: unknown) => void }[] = [];
    invoke.mockImplementation((cmd: unknown) =>
      cmd === 'remote_connect' ? new Promise((resolve, reject) => answers.push({ resolve, reject })) : Promise.resolve(undefined),
    );
    const { svc, links, ports } = setup();
    const first = svc.connect('r1');
    const second = svc.connect('r1');
    answers[1].resolve({ port: 2, token: 't' });
    await second;
    answers[0].resolve({ port: 1, token: 't' });
    await first;
    expect(ports).toEqual([[2, 't']]);
    expect(links[0].closed).toBe(false);

    const third = svc.connect('r1');
    const fourth = svc.connect('r1');
    answers[3].resolve({ port: 4, token: 't' });
    await fourth;
    links[1].state.next('connected');
    answers[2].reject('this remote changed while connecting: try again');
    await third;
    expect(svc.status()['r1']).toEqual({ state: 'connected' });
  });

  it('a connect overtaken by a removal installs nothing', async () => {
    let answer!: (c: unknown) => void;
    invoke.mockImplementation((cmd: unknown) =>
      cmd === 'remote_connect' ? new Promise((resolve) => (answer = resolve)) : Promise.resolve(undefined),
    );
    const { svc, links } = setup();
    const connecting = svc.connect('r1');
    await svc.remove('r1');
    answer({ port: 1, token: 't' });
    await connecting;
    expect(links.length).toBe(0);
    expect(svc.status()['r1']).toBeUndefined();
  });

  it('a start the app says ran nothing keeps why the last one failed', async () => {
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      if (cmd === 'app_install_id') return { id: 'mac-1', name: 'Mac' };
      if (cmd === 'remote_claude_start') return false;
      return undefined;
    });
    const { svc, links, here } = setup();
    await svc.init();
    links[0].answer = (m) => (m === 'claude_wanted' ? [{ agentId: 'a1' }] : undefined);
    here.fail('a1', { reason: 'start', detail: 'no such remote' });
    links[0].listeners.get('claude-wanted')!({ appId: 'mac-1', agentId: 'a1' });
    await new Promise((r) => setTimeout(r));
    expect(invoke).toHaveBeenCalledWith('remote_claude_start', expect.anything());
    expect(here.failures()['a1']).toEqual({ reason: 'start', detail: 'no such remote' });
  });

  it('a failed start stays said until a new start succeeds', async () => {
    let fails = true;
    invoke.mockImplementation(async (cmd: unknown) => {
      if (cmd === 'remotes_list') return [box];
      if (cmd === 'remote_connect') return { port: 5555, token: 'tok' };
      if (cmd === 'app_install_id') return { id: 'mac-1', name: 'Mac' };
      if (cmd === 'remote_claude_start' && fails) throw 'no such remote';
      return undefined;
    });
    const { svc, links, here } = setup();
    await svc.init();
    links[0].answer = (m) => (m === 'claude_wanted' ? [{ agentId: 'a1' }] : undefined);
    const wanted = () => links[0].listeners.get('claude-wanted')!({ appId: 'mac-1', agentId: 'a1' });
    const failed = { reason: 'start', detail: 'no such remote' };
    wanted();
    await new Promise((r) => setTimeout(r));
    expect(here.failures()['a1']).toEqual(failed);
    here.retry('a1');
    expect(here.failures()['a1']).toEqual(failed);
    fails = false;
    wanted();
    expect(here.failures()['a1']).toEqual(failed);
    await new Promise((r) => setTimeout(r));
    expect(here.failures()['a1']).toBeUndefined();
    // Any other failure goes as the tab is tried again.
    here.fail('a1', { reason: 'crashed' });
    here.retry('a1');
    expect(here.failures()['a1']).toBeUndefined();
  });
});
