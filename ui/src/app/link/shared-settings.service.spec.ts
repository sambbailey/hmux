import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { HmuxApi, WorkspaceDto, WorkspaceLinkDto } from '../api.service';
import { LOCAL, RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';
import { SharedSettingsService } from './shared-settings.service';

const link: WorkspaceLinkDto = { remoteId: 'box', remoteName: 'devbox', remoteWorkspaceId: 'r1', remotePath: '/p', autoBringIn: false, pushAfter: false, shareSettings: true };
const ws = (id: string, over: Partial<WorkspaceLinkDto> = {}): WorkspaceDto => ({ id, name: id, path: '/a', agents: [], groups: [], link: { ...link, remoteWorkspaceId: `r-${id}`, ...over } });

describe('SharedSettingsService', () => {
  const workspaces = signal<WorkspaceDto[]>([]);
  const online = signal(true);
  let configs: Record<string, Record<string, unknown>>;
  let writes: { id: string; partial: Record<string, unknown> }[];
  let reads: number;
  let refuses: string[];
  let changed: (e: { workspaceId: string | null }) => void;
  let svc: SharedSettingsService;

  const settle = async () => {
    for (let i = 0; i < 5; i++) {
      TestBed.tick();
      await new Promise((r) => setTimeout(r));
    }
  };

  async function start(): Promise<void> {
    TestBed.configureTestingModule({
      providers: [
        {
          provide: RoutingTransport,
          useValue: {
            call: async (method: string, a: { connectionId: string; workspaceId: string; partial?: Record<string, unknown> }) => {
              const key = `${a.connectionId} ${a.workspaceId}`;
              if (method === 'board_config_get') {
                reads++;
                return { effective: { ...configs[key] } };
              }
              const partial = a.partial!;
              const bad = Object.keys(partial).filter((k) => refuses.includes(k));
              if (bad.length) throw { errors: bad.map((k) => ({ key: k, message: 'no' })) };
              writes.push({ id: a.workspaceId, partial });
              Object.assign(configs[key], partial);
              return { effective: { ...configs[key] } };
            },
          },
        },
        { provide: HmuxApi, useValue: { onBoardConfigChanged: async (cb: typeof changed) => ((changed = cb), () => {}) } },
        { provide: LinkService, useValue: { online: () => online, options: async () => {} } },
        { provide: WorkspaceStore, useValue: { workspaces } },
      ],
    });
    svc = TestBed.inject(SharedSettingsService);
    await settle();
  }

  beforeEach(() => {
    online.set(true);
    workspaces.set([ws('w1')]);
    writes = [];
    reads = 0;
    refuses = [];
    configs = {
      [`${LOCAL} w1`]: { auto_start: true, max_concurrent: 2, review: 'a' },
      [`${LOCAL} w2`]: { auto_start: true },
      'box r-w1': { auto_start: true, max_concurrent: 3, review: 'a' },
      'box r-w2': { auto_start: true },
    };
  });

  const change = async (key: string, value: unknown, ws: string | null = 'w1') => {
    configs[`${LOCAL} w1`][key] = value;
    changed({ workspaceId: ws });
    await settle();
  };

  it('writes a change on the Mac to the remote, never its Run at once', async () => {
    await start();
    expect(writes).toEqual([]);
    await change('auto_start', false);
    expect(writes).toEqual([{ id: 'r-w1', partial: { auto_start: false } }]);
    expect(svc.remote('w1')()?.['max_concurrent']).toBe(3);
    expect(svc.left('w1')()).toEqual([]);
  });

  it('copies a change made while offline at the next connection', async () => {
    await start();
    online.set(false);
    await settle();
    await change('auto_start', false);
    expect(writes).toEqual([]);
    online.set(true);
    await settle();
    expect(writes).toEqual([{ id: 'r-w1', partial: { auto_start: false } }]);
  });

  it('writes nothing until the link shares, and says what would change', async () => {
    workspaces.set([ws('w1', { shareSettings: false })]);
    configs['box r-w1']['review'] = 'b';
    await start();
    await change('auto_start', false);
    expect(writes).toEqual([]);
    expect(svc.remote('w1')()?.['review']).toBe('b');
    expect((await svc.preview('w1')).map((d) => d.key)).toEqual(['auto_start', 'review']);
    await svc.share('w1');
    expect(writes).toEqual([{ id: 'r-w1', partial: { auto_start: false, review: 'a' } }]);
  });

  it('a change of the global defaults reaches every linked workspace', async () => {
    workspaces.set([ws('w1'), ws('w2')]);
    await start();
    configs[`${LOCAL} w2`]['auto_start'] = false;
    await change('auto_start', false, null);
    expect(writes.map((w) => w.id).sort()).toEqual(['r-w1', 'r-w2']);
  });

  it('a refused key is left out and named', async () => {
    refuses = ['review'];
    configs['box r-w1'] = { auto_start: false, review: 'b' };
    await start();
    expect(writes).toEqual([{ id: 'r-w1', partial: { auto_start: true } }]);
    expect(svc.left('w1')()).toEqual(['review']);
  });

  it('quick changes make at most one run and one more', async () => {
    await start();
    reads = 0;
    configs[`${LOCAL} w1`]['auto_start'] = false;
    for (let i = 0; i < 4; i++) changed({ workspaceId: 'w1' });
    await settle();
    expect(reads).toBe(4);
    expect(writes.length).toBe(1);
  });
});
