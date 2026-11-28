import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));

import { useMockApi, createAgmenApi, createAgentMenu } from './api.provider';
import { AgmenApi } from './api.service';
import { MockAgmenApi, MockAgentMenuService } from './mock-api';
import { AgentMenuService } from './agent-menu.service';

function win(search: string, tauri: boolean) {
  const w: Record<string, unknown> = { location: { search } };
  if (tauri) w['__TAURI_INTERNALS__'] = {};
  return w as unknown as Window;
}

describe('api provider selection', () => {
  it('uses the mock only outside Tauri with ?mock=1', () => {
    expect(useMockApi(win('?mock=1', false))).toBe(true);
    expect(useMockApi(win('?foo=2&mock=1', false))).toBe(true);
  });

  it('never uses the mock inside Tauri', () => {
    expect(useMockApi(win('?mock=1', true))).toBe(false);
    expect(useMockApi(win('', true))).toBe(false);
  });

  it('needs the mock flag in the browser', () => {
    expect(useMockApi(win('', false))).toBe(false);
    expect(useMockApi(win('?mock=0', false))).toBe(false);
    expect(useMockApi(win('?mock=true', false))).toBe(false);
  });

  it('factories return the real or mock implementation', () => {
    expect(createAgmenApi(win('', true))).toBeInstanceOf(AgmenApi);
    expect(createAgmenApi(win('', true))).not.toBeInstanceOf(MockAgmenApi);
    expect(createAgmenApi(win('?mock=1', false))).toBeInstanceOf(MockAgmenApi);
    expect(createAgentMenu(win('', true))).toBeInstanceOf(AgentMenuService);
    expect(createAgentMenu(win('?mock=1', false))).toBeInstanceOf(MockAgentMenuService);
  });
});

describe('MockAgmenApi', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('has one workspace with agents in every status', async () => {
    const s = await new MockAgmenApi().getState();
    expect(s.workspaces.length).toBe(1);
    expect(s.workspaces[0].name).toBe('Remux');
    expect(s.workspaces[0].agents.map((a) => a.status).sort()).toEqual([
      'done',
      'idle',
      'needs_you',
      'running',
      'stopped',
    ]);
  });

  it('streams ANSI transcript bytes on attach', async () => {
    const api = new MockAgmenApi();
    const chunks: Uint8Array[] = [];
    const gen = await api.attachPane('a1', 100, 30, (b) => chunks.push(b));
    await vi.advanceTimersByTimeAsync(5000);
    const text = new TextDecoder().decode(new Uint8Array(chunks.flatMap((c) => Array.from(c))));
    expect(text).toContain('\x1b[');
    expect(text.length).toBeGreaterThan(200);
    await api.detachPane('a1', gen);
  });

  it('emits status changes over time', async () => {
    const api = new MockAgmenApi();
    const seen: string[] = [];
    const un = await api.onAgentStatus((e) => seen.push(e.status));
    await vi.advanceTimersByTimeAsync(10000);
    expect(seen.length).toBeGreaterThan(0);
    un();
  });
});
