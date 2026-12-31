import { ENVIRONMENT_INITIALIZER, inject, InjectionToken, Provider } from '@angular/core';
import { RemotesService } from './remotes.service';
import { invoke } from '@tauri-apps/api/core';
import { HmuxApi } from './api.service';
import { SERVER_STATUS, ServerStatus, serverStatus } from './server-state';
import { Transport } from './transport';
import { RoutingTransport } from './transport-routing';
import { LocalTransport, ServerAddress, serverUrl } from './transport-server';
import { TauriTransport } from './transport-tauri';
import { defaultBackoff, WsTransport } from './transport-ws';
import { AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import type { MockScenario, MockUsage } from './mock-api';

/**
 * Dev-only browser mock: on only when the page runs outside Tauri (no
 * `__TAURI_INTERNALS__`) and the URL has `?mock=1`. Inside the app it is never
 * used, whatever the URL says. `&still=1` freezes the status cycle.
 */
export function useMockApi(win: Window): boolean {
  if ('__TAURI_INTERNALS__' in win) return false;
  return new URLSearchParams(win.location?.search ?? '').get('mock') === '1';
}

/** Null when the runtime is in the app; rejects when its server is not there. */
async function serverConnection(): Promise<ServerAddress | null> {
  try {
    return (await invoke<ServerAddress | null>('server_connection')) ?? null;
  } catch (e) {
    if (/server_connection not found/.test(String(e))) return null;
    throw e;
  }
}

/** This machine's runtime: the app's own, or the server hmux QA is a client of. */
export function createLocalTransport(win: Window): Transport {
  if (useMockApi(win)) {
    const params = new URLSearchParams(win.location.search);
    const link = mock.MOCK_LINK_SCENES.find((k) => k === params.get('link'));
    return new mock.MockTransport(params.get('scenario'), link);
  }
  const app = new TauriTransport();
  if (!('__TAURI_INTERNALS__' in win)) return app;
  return new LocalTransport(
    app,
    serverConnection,
    ({ port, token }) =>
      new WsTransport({
        url: serverUrl(port),
        token,
        backoffMs: (n) => Math.min(defaultBackoff(n), 1000),
        holdInput: true,
      }),
  );
}

let mock: typeof import('./mock-api');

/** Load the mock before Angular boots, only when it is on: it is a chunk of its own, not part of the app's bundle. */
export async function loadMockApi(win: Window): Promise<void> {
  if (useMockApi(win)) mock = await import('./mock-api');
}

/** With a router the API reaches the app's own runtime and any remotes. */
export function createHmuxApi(win: Window, router?: RoutingTransport): HmuxApi {
  if (!useMockApi(win)) return router ? HmuxApi.over(router) : new HmuxApi();
  const params = new URLSearchParams(win.location.search);
  const scenario = params.get('scenario');
  const known: MockScenario[] = ['full', 'empty', 'new', 'limit', 'crowd', 'terminals', 'simulators', 'team', 'overview', 'overview-many', 'overview-idle', 'checks', 'linked', 'disk'];
  const pick = known.find((k) => k === scenario) ?? 'full';
  const usageKinds: MockUsage[] = ['normal', 'hot', 'fast', 'stale', 'none'];
  const usage = usageKinds.find((k) => k === params.get('usage')) ?? 'normal';
  const git = mock.MOCK_GIT_KINDS.find((k) => k === params.get('git')) ?? 'dirty-ahead';
  const api = new mock.MockHmuxApi(pick, params.get('still') === '1', usage, git);
  // `&link=unlinked` seeds the remote only, for Settings before a link.
  if (params.has('link') && params.get('link') !== 'unlinked') api.linkWorkspace();
  return api as unknown as HmuxApi;
}

/** The mock's devbox: connected, or gone a moment after it was (`&link=offline`). */
export function seedMockRemote(win: Window, remotes: RemotesService, router: RoutingTransport): void {
  const scene = new URLSearchParams(win.location.search).get('link');
  if (scene === null) return;
  const id = mock.MOCK_LINK_REMOTE.id;
  // Before the status: a connected remote is asked at once.
  router.addRemote(id, new mock.MockRemoteTransport(null, mock.MOCK_LINK_SCENES.find((k) => k === scene)));
  remotes.remotes.set([mock.MOCK_LINK_REMOTE]);
  remotes.status.set({ [id]: { state: 'connected' } });
  if (scene === 'offline') setTimeout(() => remotes.status.set({ [id]: { state: 'offline' } }), 1500);
}

export function createAgentMenu(win: Window): AgentMenuService {
  return useMockApi(win)
    ? (new mock.MockAgentMenuService() as unknown as AgentMenuService)
    : new AgentMenuService();
}

export function createWorkspaceMenu(win: Window): WorkspaceMenuService {
  return useMockApi(win)
    ? (new mock.MockWorkspaceMenuService() as unknown as WorkspaceMenuService)
    : new WorkspaceMenuService();
}

/** Null where there is no server to wait for. The mock's `&server=` shows each screen. */
export function createServerStatus(win: Window, local: Transport): ServerStatus | null {
  if (useMockApi(win)) return mock.mockServerStatus(new URLSearchParams(win.location.search).get('server'));
  return local instanceof LocalTransport ? serverStatus(local) : null;
}

const LOCAL_TRANSPORT = new InjectionToken<Transport>('local transport');

export function provideHmuxApi(): Provider[] {
  return [
    { provide: LOCAL_TRANSPORT, useFactory: () => createLocalTransport(window) },
    { provide: RoutingTransport, useFactory: () => new RoutingTransport(inject(LOCAL_TRANSPORT)) },
    { provide: SERVER_STATUS, useFactory: () => createServerStatus(window, inject(LOCAL_TRANSPORT)) },
    { provide: HmuxApi, useFactory: () => createHmuxApi(window, inject(RoutingTransport)) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
    { provide: WorkspaceMenuService, useFactory: () => createWorkspaceMenu(window) },
    {
      provide: ENVIRONMENT_INITIALIZER,
      multi: true,
      useValue: () => {
        if (useMockApi(window)) seedMockRemote(window, inject(RemotesService), inject(RoutingTransport));
      },
    },
  ];
}
