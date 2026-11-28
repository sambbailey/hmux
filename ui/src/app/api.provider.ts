import { Provider } from '@angular/core';
import { AgmenApi } from './api.service';
import { AgentMenuService } from './agent-menu.service';
import { MockAgentMenuService, MockAgmenApi } from './mock-api';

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
  return useMockApi(win) ? (new MockAgmenApi() as unknown as AgmenApi) : new AgmenApi();
}

export function createAgentMenu(win: Window): AgentMenuService {
  return useMockApi(win)
    ? (new MockAgentMenuService() as unknown as AgentMenuService)
    : new AgentMenuService();
}

export function provideAgmenApi(): Provider[] {
  return [
    { provide: AgmenApi, useFactory: () => createAgmenApi(window) },
    { provide: AgentMenuService, useFactory: () => createAgentMenu(window) },
  ];
}
