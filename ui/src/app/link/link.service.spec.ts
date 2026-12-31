import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { Subject } from 'rxjs';
import { vi } from 'vitest';
import { WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { RemoteDto, RemotesService, RemoteStatus } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';
import { linkState } from './testing';

const link: WorkspaceLinkDto = { remoteId: 'box', remoteName: 'devbox', remoteWorkspaceId: 'r1', remotePath: '/home/sam/app', autoBringIn: false, pushAfter: false };
const ws = (over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id: 'w1', name: 'app', path: '/a', agents: [], groups: [], isRepo: true, link, ...over });

describe('LinkService', () => {
  let calls: { method: string; args: Record<string, unknown> }[];
  let answers: Record<string, (a: Record<string, unknown>) => unknown>;
  let events: Record<string, (d: unknown) => void>;
  const status = signal<Record<string, RemoteStatus>>({});
  const remotes = signal<RemoteDto[]>([]);
  const workspaces = signal<WorkspaceDto[]>([]);
  let svc: LinkService;

  const settle = async (ms = 0) => {
    TestBed.tick();
    await vi.advanceTimersByTimeAsync(ms);
  };
  const named = (m: string) => calls.filter((c) => c.method === m);
  const to = (m: string) => named(m).map((c) => c.args['connectionId']);

  async function start(state = linkState()): Promise<void> {
    answers['link_state'] ??= () => state;
    TestBed.configureTestingModule({
      providers: [
        {
          provide: RoutingTransport,
          useValue: {
            resync$: new Subject<void>(),
            call: async (method: string, args: Record<string, unknown>) => {
              calls.push({ method, args });
              return answers[method]?.(args) as unknown;
            },
            on: async (e: string, cb: (d: unknown) => void) => ((events[e] = cb), () => {}),
          },
        },
        { provide: RemotesService, useValue: { remotes, status } },
        { provide: WorkspaceStore, useValue: { workspaces } },
      ],
    });
    svc = TestBed.inject(LinkService);
    await settle(1100);
  }

  beforeEach(() => {
    vi.useFakeTimers();
    calls = [];
    events = {};
    answers = {
      link_info: () => ({ path: '/home/sam/app', base: 'master', isRepo: true, trusted: true }),
      link_tickets: () => [],
      open_tickets: () => [],
      link_send: () => ({ sha: 'abc' }),
      link_receive: () => ({ kind: 'upToDate' }),
    };
    remotes.set([{ id: 'box', name: 'devbox', sshHost: 'devbox', sshUser: 'sam', daemonPort: 7777 }]);
    status.set({ box: { state: 'connected' } });
    workspaces.set([ws(), ws({ id: 'r1', connectionId: 'box', link: undefined })]);
  });
  afterEach(() => vi.useRealTimers());

  it('collects when the remote is connected', async () => {
    await start(linkState({ tip: 't1' }));
    expect(to('link_here')).toEqual(['box']);
    expect(to('link_tickets')).toEqual(['box']);
    const fetch = named('link_fetch')[0].args;
    expect(fetch['connectionId']).toBe(LOCAL);
    expect(fetch['end']).toEqual({ remoteId: 'box', name: 'devbox', sshHost: 'devbox', sshUser: 'sam', path: '/home/sam/app', base: 'master', isRepo: true, trusted: true });
    expect(svc.state('w1')()?.tip).toBe('t1');
    expect(svc.state('r1')()).toBeNull();
  });

  it('makes one fetch for several board changes within a second', async () => {
    await start();
    const before = named('link_fetch').length;
    for (let i = 0; i < 4; i++) {
      events['board-changed']({ workspaceId: 'r1' });
      await settle(100);
    }
    events['board-changed']({ workspaceId: 'other' });
    await settle(1100);
    expect(named('link_fetch')).toHaveLength(before + 1);
  });

  it('looks again when the board moves only while a fix ticket is open', async () => {
    await start(linkState({ tip: 't1', otherCommits: 1 }));
    const looks = () => named('link_state').length;
    let before = looks();
    events['board-changed']({ workspaceId: 'w1' });
    await settle(1100);
    expect(looks()).toBe(before);
    answers['link_state'] = () => linkState({ tip: 't1', otherCommits: 1, fixing: { id: 49, label: 'T-49', state: 'review' } });
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    before = looks();
    const fetched = named('link_fetch').length;
    events['board-changed']({ workspaceId: 'w1' });
    events['board-changed']({ workspaceId: 'w1' });
    await settle(1100);
    expect(looks()).toBe(before + 1);
    expect(named('link_fetch')).toHaveLength(fetched);
  });

  it('says it is here every 60 seconds', async () => {
    await start();
    await settle(120_000);
    expect(to('link_here')).toEqual(['box', 'box', 'box']);
  });

  it('answers a remote that wants the base', async () => {
    await start();
    calls = [];
    events['link-wants-base']({ workspaceId: 'r1', nonce: 7 });
    await settle();
    expect(calls.map((c) => c.method).filter((m) => m !== 'link_info')).toEqual(['link_send', 'link_receive', 'link_base_ready']);
    expect(named('link_receive')[0].args).toEqual({ connectionId: 'box', workspaceId: 'r1', sha: 'abc' });
    expect(named('link_base_ready')[0].args).toEqual({ connectionId: 'box', workspaceId: 'r1', nonce: 7 });
  });

  it('still says ready when sending fails', async () => {
    await start();
    answers['link_send'] = () => Promise.reject('no route');
    events['link-wants-base']({ workspaceId: 'r1', nonce: 8 });
    await settle();
    expect(named('link_base_ready')).toHaveLength(1);
    expect(named('link_receive')).toHaveLength(0);
  });

  it('sends to the remote after work was brought in, once', async () => {
    let state = linkState();
    answers['link_state'] = () => state;
    await start();
    state = linkState({ outcome: { kind: 'done', tickets: 2, pushed: false } });
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    expect(named('link_send')).toHaveLength(1);
    expect(named('link_receive')).toHaveLength(1);
  });

  it('shows a clash on the remote as the outcome', async () => {
    let state = linkState();
    answers['link_state'] = () => state;
    await start();
    answers['link_receive'] = () => ({ kind: 'clash', paths: ['a.ts'] });
    state = linkState({ outcome: { kind: 'done', tickets: 1, pushed: false } });
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    expect(svc.state('w1')()?.outcome).toEqual({ kind: 'clash', paths: ['a.ts'] });
  });

  it('tells an older remote to update', async () => {
    await start();
    answers['link_info'] = () => Promise.reject({ code: 'not_found', message: 'no such method: link_info' });
    await expect(svc.link('w1', 'box', 'r1')).rejects.toBe('Update hmux on devbox to link it.');
    expect(named('link_set')).toHaveLength(0);
  });

  describe('bringing in by itself', () => {
    const auto = () => workspaces.set([ws({ link: { ...link, autoBringIn: true } })]);
    const waiting = (over = {}) => linkState({ tip: 't1', otherCommits: 1, ...over });
    const changed = async () => {
      events['board-changed']({ workspaceId: 'r1' });
      await settle(1100);
    };

    it('brings in once per tip', async () => {
      auto();
      await start(waiting());
      await changed();
      expect(named('link_bring_in')).toHaveLength(1);
      answers['link_state'] = () => waiting({ tip: 't2' });
      await changed();
      expect(named('link_bring_in')).toHaveLength(2);
    });

    it.each([
      ['rewritten', { rewritten: true }],
      ['failed before', { outcome: { kind: 'checksFailed', outputTail: 'x' } }],
      ['nothing waiting', { otherCommits: 0 }],
      ['being fixed on a ticket', { fixing: { id: 49, label: 'T-49', state: 'in_progress' } }],
    ])('does not when %s', async (_, over) => {
      auto();
      await start(waiting(over));
      expect(named('link_bring_in')).toHaveLength(0);
    });

    it('does not bring back what was undone', async () => {
      auto();
      await start(waiting({ skipped: true }));
      expect(named('link_bring_in')).toHaveLength(0);
    });

    it('does not when the setting is off', async () => {
      await start(waiting());
      expect(named('link_bring_in')).toHaveLength(0);
    });
  });

  it('remembers when the remote was last seen and what ran there', async () => {
    answers['open_tickets'] = () => [{ workspaceId: 'r1', state: 'in_progress' }, { workspaceId: 'r1', state: 'done' }, { workspaceId: 'zz', state: 'in_progress' }];
    await start();
    expect(svc.online('w1')()).toBe(true);
    vi.setSystemTime(5_000_000);
    status.set({ box: { state: 'offline' } });
    await settle();
    expect(svc.online('w1')()).toBe(false);
    expect(svc.lastSeen('w1')()).toEqual({ at: 5_000_000, running: 1 });
  });

  it('does not bring in when the fetch before it fails', async () => {
    await start();
    answers['link_fetch'] = () => Promise.reject('key locked');
    await svc.bringIn('w1');
    expect(named('link_bring_in')).toHaveLength(0);
    expect(svc.state('w1')()?.outcome).toEqual({ kind: 'failed', message: 'key locked' });
  });

  it('ignores a look that answers after a newer one', async () => {
    await start();
    const replies: ((s: unknown) => void)[] = [];
    answers['link_state'] = () => new Promise((r) => replies.push(r));
    events['link-changed']({ workspaceId: 'w1' });
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    replies[1](linkState({ phase: 'idle', tip: 'new' }));
    replies[0](linkState({ phase: 'bringingIn', tip: 'old' }));
    await settle();
    expect(svc.state('w1')()?.tip).toBe('new');
  });

  it('keeps "Bring in anyway" through Try again', async () => {
    await start(linkState({ tip: 't1', rewritten: true }));
    await svc.bringIn('w1', true);
    await svc.bringIn('w1');
    expect(named('link_bring_in').map((c) => c.args['acceptRewritten'])).toEqual([true, true]);
  });

  it('sends again when the remote had uncommitted files', async () => {
    let state = linkState();
    answers['link_state'] = () => state;
    await start();
    answers['link_receive'] = () => ({ kind: 'dirty', paths: ['a.ts'] });
    state = linkState({ outcome: { kind: 'done', tickets: 1, pushed: false } });
    events['link-changed']({ workspaceId: 'w1' });
    await settle();
    expect(svc.state('w1')()?.outcome).toEqual({ kind: 'dirty', paths: ['a.ts'], on: 'devbox' });
    answers['link_receive'] = () => ({ kind: 'upToDate' });
    await svc.bringIn('w1');
    expect(named('link_send')).toHaveLength(2);
    expect(named('link_bring_in')).toHaveLength(0);
    expect(svc.state('w1')()?.outcome?.kind).toBe('done');
  });

  it('shows why Claude could not be asked to fix it', async () => {
    await start();
    answers['link_fix'] = () => Promise.reject('there is nothing to bring in');
    await expect(svc.fix('w1')).rejects.toBe('there is nothing to bring in');
    expect(svc.state('w1')()?.outcome).toEqual({ kind: 'failed', message: 'there is nothing to bring in' });
  });

  it('pins the base of the remote when linking', async () => {
    await start();
    await svc.link('w1', 'box', 'r1');
    expect(named('board_config_set')[0].args).toEqual({ connectionId: 'box', workspaceId: 'r1', partial: { base_branch: 'master' } });
  });

  describe('git name and email on the remote', () => {
    const mac = { name: 'Mac Person', email: 'mac@example.com' };

    it('gives the remote the Mac\'s once the link is made', async () => {
      answers['link_identity'] = () => mac;
      answers['link_identity_fill'] = () => ({ name: 'copied', email: 'copied' });
      await start();
      calls = [];
      await expect(svc.link('w1', 'box', 'r1')).resolves.toBeNull();
      expect(calls.map((c) => c.method)).toEqual(['link_info', 'link_set', 'board_config_set', 'link_identity', 'link_identity_fill']);
      expect(named('link_identity')[0].args).toEqual({ connectionId: LOCAL, workspaceId: 'w1' });
      expect(named('link_identity_fill')[0].args).toEqual({ connectionId: 'box', workspaceId: 'r1', name: 'Mac Person', email: 'mac@example.com' });
    });

    it('leaves the remote alone when the link is refused', async () => {
      answers['link_set'] = () => Promise.reject('These two folders are different projects.');
      await start();
      await expect(svc.link('w1', 'box', 'r1')).rejects.toBe('These two folders are different projects.');
      expect(named('link_identity')).toHaveLength(0);
      expect(named('link_identity_fill')).toHaveLength(0);
    });

    it('says nothing when the remote has both', async () => {
      answers['link_identity'] = () => mac;
      answers['link_identity_fill'] = () => ({ name: 'had', email: 'had' });
      await start();
      await expect(svc.link('w1', 'box', 'r1')).resolves.toBeNull();
    });

    it('links and says what to set when the Mac has none either', async () => {
      answers['link_identity'] = () => ({ name: null, email: null });
      answers['link_identity_fill'] = () => ({ name: 'missing', email: 'missing' });
      await start();
      const note = await svc.link('w1', 'box', 'r1');
      expect(named('link_set')).toHaveLength(1);
      expect(named('link_identity_fill')[0].args).toMatchObject({ name: null, email: null });
      expect(note).toContain('devbox has no user.name or user.email');
      expect(note).toContain('git config --global user.name "Your Name"');
      expect(note).toContain('git config --global user.email "you@example.com"');
    });

    it('names only what is still missing', async () => {
      answers['link_identity'] = () => ({ name: 'Mac Person' });
      answers['link_identity_fill'] = () => ({ name: 'copied', email: 'missing' });
      await start();
      const note = await svc.link('w1', 'box', 'r1');
      expect(note).toContain('no user.email');
      expect(note).not.toContain('user.name');
    });

    it('still links to a remote that cannot check', async () => {
      answers['link_identity'] = () => mac;
      answers['link_identity_fill'] = () => Promise.reject({ code: 'not_found', message: 'no such method: link_identity_fill' });
      await start();
      await expect(svc.link('w1', 'box', 'r1')).resolves.toBeNull();
      expect(named('link_set')).toHaveLength(1);
    });

    it('says when the remote could not be checked', async () => {
      answers['link_identity_fill'] = () => Promise.reject('no space left on device');
      await start();
      const note = await svc.link('w1', 'box', 'r1');
      expect(note).toBe("Linked, but git's name and email on devbox could not be checked: no space left on device");
    });
  });
});
