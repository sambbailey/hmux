import { Provider } from '@angular/core';
import { HmuxApi } from './api.service';
import { AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';
import { MockAgentMenuService, MockHmuxApi, MOCK_GIT_KINDS, MockScenario, MockUsage, MockWorkspaceMenuService } from './mock-api';

/**
 * Dev-only browser mock: on only when the page runs outside Tauri (no
 * `__TAURI_INTERNALS__`) and the URL has `?mock=1`. Inside the app it is never
 * used, whatever the URL says. `&still=1` freezes the status cycle.
 */
export function useMockApi(win: Window): boolean {
  if ('__TAURI_INTERNALS__' in win) return false;
  return new URLSearchParams(win.location?.search ?? '').get('mock') === '1';
}

export function createHmuxApi(win: Window): HmuxApi {
  if (!useMockApi(win)) return new HmuxApi();
  const params = new URLSearchParams(win.location.search);
  const scenario = params.get('scenario');
  const known: MockScenario[] = ['full', 'empty', 'new'];
  const pick = known.find((k) => k === scenario) ?? 'full';
  const usageKinds: MockUsage[] = ['normal', 'hot', 'stale', 'none'];
  const usage = usageKinds.find((k) => k === params.get('usage')) ?? 'normal';
  const git = MOCK_GIT_KINDS.find((k) => k === params.get('git')) ?? 'dirty-ahead';
  return new MockHmuxApi(pick, params.get('still') === '1', usage, git) as unknown as HmuxApi;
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

export function provideHmuxApi(): Provider[] {
  return [
    { provide: HmuxApi, useFactory: () => createHmuxApi(window) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
    { provide: WorkspaceMenuService, useFactory: () => createWorkspaceMenu(window) },
  ];
}
