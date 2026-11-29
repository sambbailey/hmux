import { Provider } from '@angular/core';
import { AgmenApi } from './api.service';
import { AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import { MockAgentMenuService, MockAgmenApi, MockScenario, MockWorkspaceMenuService } from './mock-api';

/**
 * Dev-only browser mock: on only when the page runs outside Tauri (no
 * `__TAURI_INTERNALS__`) and the URL has `?mock=1`. Inside the app it is never
 * used, whatever the URL says.
 */
export function useMockApi(win: Window): boolean {
  if ('__TAURI_INTERNALS__' in win) return false;
  return new URLSearchParams(win.location?.search ?? '').get('mock') === '1';
}

export function createAgmenApi(win: Window): AgmenApi {
  if (!useMockApi(win)) return new AgmenApi();
  const scenario = new URLSearchParams(win.location.search).get('scenario');
  const known: MockScenario[] = ['full', 'empty', 'new'];
  const pick = known.find((k) => k === scenario) ?? 'full';
  return new MockAgmenApi(pick) as unknown as AgmenApi;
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

export function provideAgmenApi(): Provider[] {
  return [
    { provide: AgmenApi, useFactory: () => createAgmenApi(window) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
    { provide: WorkspaceMenuService, useFactory: () => createWorkspaceMenu(window) },
  ];
}
