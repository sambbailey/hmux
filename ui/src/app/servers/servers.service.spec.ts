import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, ServersDto } from '../api.service';
import { ServersService } from './servers.service';
import { server } from './testing';

const list = (...names: string[]): ServersDto => ({ servers: names.map((n) => server({ id: n, name: n })), available: ['nas'] });

function setup(servers: () => Promise<ServersDto>) {
  let changed = () => {};
  const api = {
    servers: vi.fn(servers),
    onServersChanged: vi.fn(async (cb: () => void) => ((changed = cb), () => {})),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const svc = TestBed.inject(ServersService);
  const settle = () => new Promise((r) => setTimeout(r));
  return { svc, api, settle, change: () => changed(), names: () => svc.servers().map((s) => s.name) };
}

describe('ServersService', () => {
  it('fetches on first use, and again when something changed', async () => {
    let now = list('web-1');
    const s = setup(async () => now);
    expect(s.svc.byId('web-1')).toBeUndefined();
    await s.settle();
    expect(s.svc.byId('web-1')?.name).toBe('web-1');
    expect(s.svc.available()).toEqual(['nas']);
    now = list('web-1', 'db-1');
    s.change();
    await s.settle();
    expect(s.names()).toEqual(['web-1', 'db-1']);
    expect(s.api.onServersChanged).toHaveBeenCalledTimes(1);
  });

  it('keeps its list when fetching again fails', async () => {
    let fail = false;
    const s = setup(async () => {
      if (fail) throw 'gone';
      return list('web-1');
    });
    s.svc.init();
    await s.settle();
    fail = true;
    s.change();
    await s.settle();
    expect(s.names()).toEqual(['web-1']);
  });

  it('an older answer that comes late is dropped', async () => {
    const answers: ((d: ServersDto) => void)[] = [];
    const s = setup(() => new Promise((r) => answers.push(r)));
    s.svc.init();
    void s.svc.refresh();
    answers[1](list('new'));
    answers[0](list('old'));
    await s.settle();
    expect(s.names()).toEqual(['new']);
  });
});
