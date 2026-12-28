import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { BehaviorSubject, Subject } from 'rxjs';
import { PhoneAlertsService } from './phone-alerts.service';
import { RemoteDto, RemotesService, RemoteStatus } from './remotes.service';
import { RoutingTransport } from './transport-routing';

interface Phone { id: string; name: string; lastAlertMs: number | null; error: string | null }

/** A machine's server, as far as phone alerts go. */
class Server {
  state$ = new BehaviorSubject('connected');
  resync$ = new Subject<void>();
  calls: [string, unknown][] = [];
  cbs = new Map<string, ((d: unknown) => void)[]>();
  on_ = true;
  phones: Phone[] = [];
  removed: string[] = [];
  old = false;
  async call(method: string, args?: { on: boolean; removed: string[] }) {
    this.calls.push([method, args]);
    if (this.old) throw { code: 'not_found', message: `no such method: ${method}` };
    if (method === 'phone_alerts') return { on: this.on_, phones: [...this.phones], removed: [...this.removed] };
    if (method === 'phone_alerts_sync') {
      this.on_ = args!.on;
      this.removed = [...new Set([...this.removed, ...args!.removed])];
      this.phones = this.phones.filter((p) => !this.removed.includes(p.id));
    }
    return null;
  }
  async on(event: string, cb: (d: unknown) => void) {
    this.cbs.set(event, [...(this.cbs.get(event) ?? []), cb]);
    return () => {};
  }
  emit(event: string) {
    for (const cb of this.cbs.get(event) ?? []) cb(null);
  }
  made(method: string) {
    return this.calls.filter((c) => c[0] === method).map((c) => c[1]);
  }
}

const phone = (p: Partial<Phone> = {}): Phone => ({ id: 'p', name: 'iPhone', lastAlertMs: null, error: null, ...p });
const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r));
};

async function setup(remote?: Server, prepare: (mac: Server) => void = () => {}) {
  const mac = new Server();
  prepare(mac);
  const router = new RoutingTransport(mac as never);
  const remotes = signal<RemoteDto[]>(remote ? [{ id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 }] : []);
  const status = signal<Record<string, RemoteStatus>>(remote ? { r1: { state: 'connected' } } : {});
  TestBed.configureTestingModule({
    providers: [
      { provide: RoutingTransport, useValue: router },
      { provide: RemotesService, useValue: { remotes, status } },
    ],
  });
  const svc = TestBed.inject(PhoneAlertsService);
  if (remote) router.addRemote('r1', remote as never);
  svc.start();
  await settle();
  return { svc, mac, router, status };
}

describe('PhoneAlertsService', () => {
  it('merges the same phone from two servers into one row', async () => {
    const box = new Server();
    box.phones = [phone({ lastAlertMs: 900 }), phone({ id: 'q', error: 'No push key on this machine.' })];
    const { svc } = await setup(box, (m) => (m.phones = [phone({ lastAlertMs: 500 })]));
    expect(svc.phones()).toEqual([
      { id: 'p', name: 'iPhone', lastAlertMs: 900, error: null },
      { id: 'q', name: 'iPhone', lastAlertMs: null, error: 'Box: No push key on this machine.' },
    ]);
  });

  it('names no machine when there is only this Mac', async () => {
    const { svc } = await setup(undefined, (m) => (m.phones = [phone({ error: 'Could not reach Apple.' })]));
    expect(svc.phones()[0].error).toBe('Could not reach Apple.');
  });

  it('passes owner_here from this Mac to every connected machine, and never back', async () => {
    const box = new Server();
    const { mac, status } = await setup(box);
    mac.emit('owner_here');
    await settle();
    expect(box.made('owner_here')).toHaveLength(1);
    expect(mac.made('owner_here')).toHaveLength(0);
    box.emit('owner_here');
    status.set({ r1: { state: 'offline' } });
    mac.emit('owner_here');
    await settle();
    expect(box.made('owner_here')).toHaveLength(1);
  });

  it('gives a machine this Mac’s switch and removed phones when it connects', async () => {
    const box = new Server();
    box.phones = [phone({ id: 'gone' }), phone()];
    const { svc, router } = await setup(box, (m) => {
      m.on_ = false;
      m.removed = ['gone'];
    });
    expect(box.made('phone_alerts_sync')).toEqual([{ on: false, removed: ['gone'] }]);
    expect(svc.phones().map((p) => p.id)).toEqual(['p']);
    router.notifyResync();
    await settle();
    expect(box.made('phone_alerts_sync')).toHaveLength(2);
  });

  it('switches and removes on every connected machine', async () => {
    const box = new Server();
    box.phones = [phone()];
    const { svc, mac } = await setup(box);
    await svc.setOn(false);
    expect([mac.on_, box.on_, svc.on()]).toEqual([false, false, false]);
    await svc.remove('p');
    expect([mac.removed, box.removed]).toEqual([['p'], ['p']]);
    expect(svc.phones()).toEqual([]);
  });

  it('sends a test from every machine that knows the phone', async () => {
    const box = new Server();
    box.phones = [phone()];
    const { svc, mac } = await setup(box);
    await svc.test('p');
    expect(box.made('phone_test')).toEqual([{ phoneId: 'p' }]);
    expect(mac.made('phone_test')).toEqual([]);
  });

  it('leaves out a machine without these calls', async () => {
    const box = new Server();
    box.old = true;
    const { svc } = await setup(box, (m) => (m.phones = [phone()]));
    expect(svc.phones()).toHaveLength(1);
    await svc.setOn(false);
    expect(svc.on()).toBe(false);
  });

  it('follows a change on any machine', async () => {
    const box = new Server();
    const { svc } = await setup(box);
    box.phones = [phone()];
    box.emit('phone_alerts_changed');
    await settle();
    expect(svc.phones()).toHaveLength(1);
  });

  it('does not wait for a machine that hangs', async () => {
    const box = new Server();
    const { svc, mac } = await setup(box);
    mac.phones = [phone()];
    vi.spyOn(box, 'call').mockImplementation(() => new Promise(() => {}));
    await svc.setOn(false);
    expect(svc.on()).toBe(false);
    expect(svc.phones()).toHaveLength(1);
  });

  it('an old answer does not undo a newer one', async () => {
    const { svc, mac } = await setup();
    const real = mac.call.bind(mac);
    let late: (v: unknown) => void = () => {};
    const spy = vi.spyOn(mac, 'call').mockImplementationOnce(() => new Promise((r) => (late = r)) as never);
    mac.emit('phone_alerts_changed');
    spy.mockImplementation(real);
    await svc.setOn(false);
    late({ on: true, phones: [], removed: [] });
    await settle();
    expect(svc.on()).toBe(false);
  });

  it('keeps the switch when this Mac refuses', async () => {
    const { svc, mac } = await setup();
    vi.spyOn(mac, 'call').mockRejectedValueOnce('disk full');
    await expect(svc.setOn(false)).rejects.toBe('disk full');
    expect(svc.on()).toBe(true);
  });
});
