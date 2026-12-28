import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { BehaviorSubject, Subject } from 'rxjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { RemoteDto, RemoteStatus, RemotesService } from '../app/remotes.service';
import { ConnState, PtyHandle, Transport } from '../app/transport';
import { RoutingTransport } from '../app/transport-routing';
import { NoLocal } from './no-local';
import { OpenQuestion } from '../app/open-question';
import { QuestionsService, TUNNEL_WHY } from './questions.service';

class Fake implements Transport {
  readonly state$ = new BehaviorSubject<ConnState>('connected');
  readonly resync$ = new Subject<void>();
  readonly events = new Map<string, () => void>();
  readonly sent: string[] = [];
  open: OpenQuestion[] = [];
  list: () => Promise<OpenQuestion[]> = async () => this.open;
  reply: () => Promise<{ answered: boolean }> = async () => ({ answered: true });
  asked = 0;
  async call<T>(method: string, args?: object): Promise<T> {
    if (method === 'open_questions') {
      this.asked++;
      return (await this.list()) as T;
    }
    this.sent.push((args as { key: string }).key);
    return (await this.reply()) as T;
  }
  async on(event: string, cb: (d: never) => void) {
    this.events.set(event, cb as () => void);
    return () => {};
  }
  openPty = (): Promise<PtyHandle> => Promise.reject('no');
  openSim = () => ({ input: () => {}, size: () => {}, close: () => {} });
}

const q = (key: string, askedMs: number): OpenQuestion => ({
  key, askedMs, workspaceId: 'w', workspaceName: 'hmux', from: 'T-1', kind: 'ticket', question: key, detail: null, file: null, approval: false, planChange: false,
});
const up: RemoteStatus = { state: 'connected' };
const settle = () => vi.advanceTimersByTimeAsync(150);

describe('QuestionsService', () => {
  const remotes = signal<RemoteDto[]>([]);
  const status = signal<Record<string, RemoteStatus>>({});
  let why: string | null;
  let mac: Fake;
  let box: Fake;
  let s: QuestionsService;

  beforeEach(async () => {
    vi.useFakeTimers();
    why = null;
    const router = new RoutingTransport(new NoLocal());
    mac = new Fake();
    box = new Fake();
    router.addRemote('mac', mac);
    router.addRemote('box', box);
    mac.open = [q('m1', 10), q('m2', 30)];
    box.open = [q('b1', 20)];
    remotes.set([
      { id: 'mac', name: 'MacBook', sshHost: 'm', daemonPort: 47600 },
      { id: 'box', name: 'server', sshHost: 'b', daemonPort: 7777 },
    ]);
    status.set({ mac: up, box: up });
    TestBed.configureTestingModule({
      providers: [
        { provide: RoutingTransport, useValue: router },
        { provide: RemotesService, useValue: { remotes, status } },
        { provide: TUNNEL_WHY, useValue: async () => why },
      ],
    });
    s = TestBed.inject(QuestionsService);
    TestBed.tick();
    await settle();
  });
  afterEach(() => vi.useRealTimers());

  const keys = () => s.waiting().map((w) => w.q.key);
  const find = (key: string) => s.waiting().find((w) => w.q.key === key)!;
  const setStatus = (id: string, st: RemoteStatus) => {
    status.update((m) => ({ ...m, [id]: st }));
    TestBed.tick();
  };

  it('puts every machine in one list, the longest-waiting first', () => {
    expect(keys()).toEqual(['m1', 'b1', 'm2']);
    expect(find('b1').machine).toMatchObject({ name: 'server', up: true, error: null });
  });

  it('makes one fetch of a burst of events', async () => {
    const before = mac.asked;
    mac.open = [q('m2', 30)];
    mac.events.get('board-changed')!();
    mac.events.get('acp-state')!();
    mac.events.get('acp-state')!();
    await settle();
    expect(mac.asked).toBe(before + 1);
    expect(keys()).toEqual(['b1', 'm2']);
  });

  it('keeps the questions of a machine that is down, and fetches again once it is up', async () => {
    setStatus('mac', { state: 'offline', error: 'mac did not answer.' });
    expect(keys()).toEqual(['m1', 'b1', 'm2']);
    expect(find('m1').machine).toMatchObject({ up: false, error: 'mac did not answer.' });
    expect(find('m1').machine.lastSeen).not.toBeNull();
    await expect(s.answer(find('m1'), { type: 'approve' })).rejects.toBe('Not connected to MacBook.');
    expect(mac.sent).toEqual([]);
    await expect(s.answer(find('b1'), { type: 'approve' })).resolves.toBe('answered');
    mac.open = [];
    box.open = [];
    setStatus('mac', up);
    await settle();
    expect(keys()).toEqual([]);
  });

  it('drops an answered question at once, whatever an older fetch says', async () => {
    let late!: (l: OpenQuestion[]) => void;
    mac.list = () => new Promise((r) => (late = r));
    void s.refresh();
    await expect(s.answer(find('m1'), { type: 'text', text: 'x' })).resolves.toBe('answered');
    expect(keys()).toEqual(['b1', 'm2']);
    late([q('m1', 10), q('m2', 30)]);
    await settle();
    expect(keys()).toEqual(['b1', 'm2']);
  });

  it('says when a question had already been answered', async () => {
    mac.reply = async () => ({ answered: false });
    await expect(s.answer(find('m1'), { type: 'approve' })).resolves.toBe('gone');
    expect(keys()).toEqual(['b1', 'm2']);
  });

  it('counts a lost reply as answered when the question is gone, and never sends twice', async () => {
    mac.reply = () => Promise.reject('connection lost');
    mac.open = [q('m2', 30)];
    const r = s.answer(find('m1'), { type: 'approve' });
    await settle();
    await expect(r).resolves.toBe('answered');
    expect(mac.sent).toEqual(['m1']);
  });

  it('keeps the question when the answer did not arrive', async () => {
    mac.reply = () => Promise.reject('connection lost');
    const r = expect(s.answer(find('m1'), { type: 'approve' })).rejects.toBe('It was not sent. Try again.');
    await settle();
    await r;
    expect(keys()).toContain('m1');
    expect(mac.sent).toEqual(['m1']);
  });

  it('does not guess when the machine stays away', async () => {
    mac.reply = () => Promise.reject('connection lost');
    mac.list = () => Promise.reject('not connected');
    const r = expect(s.answer(find('m1'), { type: 'approve' })).resolves.toBe('unknown');
    await vi.advanceTimersByTimeAsync(11_000);
    await r;
    expect(keys()).toContain('m1');
  });

  it('gives up on an answer that never comes back', async () => {
    mac.reply = () => new Promise(() => {});
    const r = expect(s.answer(find('m1'), { type: 'approve' })).rejects.toBe('It was not sent. Try again.');
    await vi.advanceTimersByTimeAsync(16_000);
    await r;
  });

  it("passes on the server's own error", async () => {
    mac.reply = () => Promise.reject('Claude is busy');
    await expect(s.answer(find('m1'), { type: 'approve' })).rejects.toBe('Claude is busy');
  });

  it('asks for an update when the server is too old', async () => {
    box.list = () => Promise.reject('no such method: open_questions');
    await s.refresh();
    expect(s.machines().find((m) => m.id === 'box')!.error).toBe('Update hmux on server.');
  });

  it('says a machine is silent after ten seconds, never connecting forever', async () => {
    setStatus('mac', { state: 'reconnecting' });
    const trouble = () => s.machines().find((m) => m.id === 'mac')!.trouble;
    await vi.advanceTimersByTimeAsync(8_000);
    expect(trouble()).toBeNull();
    await vi.advanceTimersByTimeAsync(4_000);
    expect(trouble()).toContain('did not answer');
    setStatus('mac', up);
    expect(trouble()).toBeNull();
  });

  it('gives the real reason once a machine is silent, when the tunnel knows it', async () => {
    why = 'SSH works, but hmux did not answer on port 47600 of m. Check that it is running.';
    setStatus('mac', { state: 'reconnecting' });
    const trouble = () => s.machines().find((m) => m.id === 'mac')!.trouble;
    await vi.advanceTimersByTimeAsync(12_000);
    expect(trouble()).toBe(why);
    why = null;
    await vi.advanceTimersByTimeAsync(2_000);
    expect(trouble()).toContain('Check that WireGuard is on');
  });

  it('says when a connected machine cannot give its questions', async () => {
    const trouble = () => s.machines().find((m) => m.id === 'box')!.trouble;
    box.list = () => Promise.reject('disk is full');
    await s.refresh();
    expect(trouble()).toBe('Could not read its questions: disk is full');
    box.list = () => Promise.reject('connection lost');
    await s.refresh();
    expect(trouble()).toBe('Could not read its questions: disk is full');
    box.list = async () => [];
    await s.refresh();
    expect(trouble()).toBeNull();
  });

  it('forgets a removed machine', () => {
    remotes.update((l) => l.filter((r) => r.id !== 'mac'));
    TestBed.tick();
    expect(keys()).toEqual(['b1']);
  });
});
