import { inject, Provider } from '@angular/core';
import { HmuxApi } from './api.service';
import { RoutingTransport } from './transport-routing';
import { TauriTransport } from './transport-tauri';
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
  const known: MockScenario[] = ['full', 'empty', 'new', 'limit', 'crowd', 'terminals'];
  const pick = known.find((k) => k === scenario) ?? 'full';
  const usageKinds: MockUsage[] = ['normal', 'hot', 'fast', 'stale', 'none'];
  const usage = usageKinds.find((k) => k === params.get('usage')) ?? 'normal';
  const git = mock.MOCK_GIT_KINDS.find((k) => k === params.get('git')) ?? 'dirty-ahead';
  return new mock.MockHmuxApi(pick, params.get('still') === '1', usage, git) as unknown as HmuxApi;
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

export function provideHmuxApi(): Provider[] {
  return [
    { provide: RoutingTransport, useFactory: () => new RoutingTransport(new TauriTransport()) },
    { provide: HmuxApi, useFactory: () => createHmuxApi(window, inject(RoutingTransport)) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
    { provide: WorkspaceMenuService, useFactory: () => createWorkspaceMenu(window) },
  ];
}
