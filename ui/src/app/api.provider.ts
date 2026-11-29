import { Provider } from '@angular/core';
import { HoottyApi } from './api.service';
import { AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import { MockAgentMenuService, MockHoottyApi, MockScenario, MockWorkspaceMenuService } from './mock-api';

/**
 * Dev-only browser mock: on only when the page runs outside Tauri (no
 * `__TAURI_INTERNALS__`) and the URL has `?mock=1`. Inside the app it is never
 * used, whatever the URL says.
 */
export function useMockApi(win: Window): boolean {
  if ('__TAURI_INTERNALS__' in win) return false;
  return new URLSearchParams(win.location?.search ?? '').get('mock') === '1';
}

export function createHoottyApi(win: Window): HoottyApi {
  if (!useMockApi(win)) return new HoottyApi();
  const scenario = new URLSearchParams(win.location.search).get('scenario');
  const known: MockScenario[] = ['full', 'empty', 'new'];
  const pick = known.find((k) => k === scenario) ?? 'full';
  return new MockHoottyApi(pick) as unknown as HoottyApi;
}

export function createAgentMenu(win: Window): AgentMenuService {
  return useMockApi(win)
    ? (new MockAgentMenuService() as unknown as AgentMenuService)
    : new AgentMenuService();
}

export function createWorkspaceMenu(win: Window): WorkspaceMenuService {
  return useMockApi(win)
    ? (new MockWorkspaceMenuService() as unknown as WorkspaceMenuService)
    : new WorkspaceMenuService();
}

export function provideHoottyApi(): Provider[] {
  return [
    { provide: HoottyApi, useFactory: () => createHoottyApi(window) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
    { provide: WorkspaceMenuService, useFactory: () => createWorkspaceMenu(window) },
  ];
}
