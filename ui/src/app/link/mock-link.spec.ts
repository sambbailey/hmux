import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));

import { createHmuxApi, createLocalTransport, loadMockApi, seedMockRemote } from '../api.provider';
import { RemoteDto, RemoteStatus, RemotesService } from '../remotes.service';
import { RoutingTransport } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';
import { MOCK_LINK, MOCK_LINK_SCENES, mockLinkState, MockLinkScene } from './mock-link';

/** `?mock=1&link=…` as the browser runs it: the real router and service over the mock's two machines. */
describe('the mock link scenes', () => {
  const win = (scene: string) => ({ location: { search: `?mock=1&link=${scene}` } }) as unknown as Window;

  beforeAll(() => loadMockApi(win('ready')));
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  async function open(scene: MockLinkScene): Promise<LinkService> {
    const router = new RoutingTransport(createLocalTransport(win(scene)));
    const remotes = { remotes: signal<RemoteDto[]>([]), status: signal<Record<string, RemoteStatus>>({}) };
    const workspaces = signal([{ id: 'w1', name: 'tallycsv', path: '/a', agents: [], groups: [], link: MOCK_LINK }]);
    TestBed.configureTestingModule({
      providers: [
        { provide: RoutingTransport, useValue: router },
        { provide: RemotesService, useValue: remotes },
        { provide: WorkspaceStore, useValue: { workspaces } },
      ],
    });
    seedMockRemote(win(scene), remotes as unknown as RemotesService, router);
    const links = TestBed.inject(LinkService);
    TestBed.tick();
    await vi.advanceTimersByTimeAsync(2000);
    return links;
  }

  it.each([...MOCK_LINK_SCENES])('%s shows its own state', async (scene) => {
    const links = await open(scene);
    expect(links.state('w1')()?.outcome).toEqual(mockLinkState(scene).outcome);
    expect(links.state('w1')()?.phase).toBe(mockLinkState(scene).phase);
  });

  it('Settings can list the devbox workspaces', async () => {
    const links = await open('ready');
    expect((await links.candidates('mock-devbox')).map((w) => w.id)).toEqual(['r1']);
  });

  it('offline remembers what was running', async () => {
    const links = await open('offline');
    expect(links.online('w1')()).toBe(false);
    expect(links.lastSeen('w1')()?.running).toBe(3);
  });

  it('each machine has its own board, and a move says it is not in the mock', async () => {
    const api = createHmuxApi(win('ready'));
    const [mine, theirs] = await Promise.all([api.boardState('w1'), api.boardState('r1')]);
    expect(theirs.tickets.map((t) => t.id)).toEqual([1000, 1001, 1002, 42, 44, 45]);
    expect(mine.tickets.some((t) => t.id === 1000)).toBe(false);
    expect((await api.boardConfigGet('r1')).effective['check_command']).toBe('');
    const transport = createLocalTransport(win('ready'));
    await expect(transport.call('ticket_moves')).resolves.toEqual([]);
    await expect(transport.call('ticket_move_out')).rejects.toMatchObject({ message: 'Not in the browser mock.' });
  });
});
