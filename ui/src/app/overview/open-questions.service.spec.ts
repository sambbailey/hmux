import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { Subject } from 'rxjs';
import { vi } from 'vitest';
import { OpenQuestion } from '../open-question';
import { RemoteDto, RemotesService, RemoteStatus } from '../remotes.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { NO_REPLY, OpenQuestionsService } from './open-questions.service';

const q = (key: string, askedMs: number): OpenQuestion => ({ key, askedMs, workspaceId: 'w', workspaceName: 'hmux', from: 'x', kind: 'permission', title: key, options: [] });
const settle = () => vi.advanceTimersByTimeAsync(150);

describe('OpenQuestionsService', () => {
  const status = signal<Record<string, RemoteStatus>>({});
  const remotes = signal<RemoteDto[]>([]);
  let lists: Record<string, () => Promise<OpenQuestion[]>>;
  let reply: () => Promise<{ answered: boolean }>;
  let asked: string[];
  let sent: unknown[];
  let events: Record<string, () => void>;
  let offs: number;
  let s: OpenQuestionsService;
  let stop: () => void;

  beforeEach(async () => {
    vi.useFakeTimers();
    asked = [];
    sent = [];
    events = {};
    offs = 0;
    lists = { [LOCAL]: async () => [{ ...q('l', 20), agentId: 'a' }], box: async () => [q('b', 10)] };
    reply = async () => ({ answered: true });
    remotes.set([{ id: 'box', name: 'build-box', sshHost: 'b', daemonPort: 7777 }]);
    status.set({ box: { state: 'connected' } });
    const router = {
      resync$: new Subject<void>(),
      call: (method: string, a: { connectionId: string }) => {
        if (method === 'open_questions') return asked.push(a.connectionId), lists[a.connectionId]();
        sent.push({ method, ...a });
        return reply();
      },
      on: async (e: string, cb: () => void) => ((events[e] = cb), () => void offs++),
    };
    TestBed.configureTestingModule({ providers: [{ provide: RoutingTransport, useValue: router }, { provide: RemotesService, useValue: { remotes, status } }] });
    s = TestBed.inject(OpenQuestionsService);
    stop = s.watch();
    TestBed.tick();
    await settle();
  });
  afterEach(() => (stop(), vi.useRealTimers()));
  const keys = () => s.open().map((o) => `${o.connection} ${o.q.key}`);

  it('lists every machine’s, the longest-waiting first', () => {
    expect(keys()).toEqual(['box b', 'local l']);
  });

  it('a dropped remote leaves nothing', async () => {
    status.set({ box: { state: 'reconnecting' } });
    TestBed.tick();
    expect(keys()).toEqual(['local l']);
    status.set({ box: { state: 'connected' } });
    TestBed.tick();
    await settle();
    expect(keys()).toEqual(['box b', 'local l']);
  });

  it('asks again after board-changed and acp-state, once for a burst', async () => {
    asked.length = 0;
    events['board-changed']();
    events['acp-state']();
    await settle();
    expect(asked).toEqual([LOCAL, 'box']);
  });

  it('stops asking, and listening, once nobody watches', async () => {
    stop();
    await settle();
    asked.length = 0;
    events['acp-state']();
    await settle();
    expect(asked).toEqual([]);
    expect(offs).toBe(2);
    stop = s.watch();
    await settle();
    expect(asked).toEqual([LOCAL, 'box']);
  });

  it('an older remote is quiet', async () => {
    const error = vi.spyOn(console, 'error');
    lists['box'] = () => Promise.reject({ code: 'not_found', message: 'no such method: open_questions' });
    events['acp-state']();
    await settle();
    expect(keys()).toContain('local l');
    expect(s.heard().has(LOCAL)).toBe(true);
    expect(error).not.toHaveBeenCalled();
  });

  it('one that lists its questions without their agents is an older hmux too', async () => {
    expect(s.heard().has('box')).toBe(false);
    lists['box'] = async () => [{ ...q('b', 10), agentId: 'x' }];
    events['acp-state']();
    await settle();
    expect(s.heard().has('box')).toBe(true);
  });

  it('answers on the machine that asked, and says when it was already answered', async () => {
    const r = { type: 'option', optionId: 'y' } as const;
    expect(await s.answer('box', 'b', r)).toBe('answered');
    expect(sent).toEqual([{ method: 'answer_open_question', connectionId: 'box', key: 'b', reply: r }]);
    expect(keys()).toEqual(['local l']);
    reply = async () => ({ answered: false });
    expect(await s.answer(LOCAL, 'l', r)).toBe('gone');
  });

  it('a late list does not bring an answered question back', async () => {
    let land: (l: OpenQuestion[]) => void = () => {};
    lists['box'] = () => new Promise((r) => (land = r));
    events['acp-state']();
    await settle();
    await s.answer('box', 'b', { type: 'skip' });
    land([q('b', 10)]);
    await vi.advanceTimersByTimeAsync(0);
    expect(keys()).toEqual(['local l']);
  });

  it('one look at a time per machine, and one more after it', async () => {
    let land: (l: OpenQuestion[]) => void = () => {};
    lists['box'] = () => new Promise((r) => (land = r));
    asked.length = 0;
    for (let i = 0; i < 4; i++) {
      events['acp-state']();
      await settle();
    }
    expect(asked.filter((m) => m === 'box').length).toBe(1);
    land([q('c', 10)]);
    await settle();
    expect(keys()).toContain('box c');
    expect(asked.filter((m) => m === 'box').length).toBe(2);
    land([q('d', 10)]);
    await settle();
    expect(keys()).toContain('box d');
    expect(asked.filter((m) => m === 'box').length).toBe(2);
  });

  it('a machine that dropped mid-look is asked when it is back', async () => {
    lists['box'] = () => new Promise(() => {});
    events['acp-state']();
    await settle();
    status.set({ box: { state: 'reconnecting' } });
    TestBed.tick();
    lists['box'] = async () => [q('e', 10)];
    status.set({ box: { state: 'connected' } });
    TestBed.tick();
    await settle();
    expect(keys()).toContain('box e');
  });

  it('a failed answer is not sent again: it says so and asks for the list', async () => {
    reply = () => Promise.reject('connection lost');
    asked.length = 0;
    await expect(s.answer('box', 'b', { type: 'skip' })).rejects.toBe(NO_REPLY);
    await settle();
    expect(sent.length).toBe(1);
    expect(asked).toContain('box');
  });

  it('a refusal says why', async () => {
    reply = () => Promise.reject('that is not an answer to this question');
    await expect(s.answer('box', 'b', { type: 'approve' })).rejects.toBe('that is not an answer to this question');
    expect(keys()).toContain('box b');
  });

  it('one that never comes back counts as failed', async () => {
    reply = () => new Promise(() => {});
    const a = expect(s.answer('box', 'b', { type: 'skip' })).rejects.toBe(NO_REPLY);
    await vi.advanceTimersByTimeAsync(15_100);
    await a;
  });
});
