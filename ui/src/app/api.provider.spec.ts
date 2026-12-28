import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));

import { invoke } from '@tauri-apps/api/core';
import { useMockApi, loadMockApi, createLocalTransport, createHmuxApi, createAgentMenu, createWorkspaceMenu } from './api.provider';
import { HmuxApi } from './api.service';
import { TauriTransport } from './transport-tauri';
import { MockTransport, MockHmuxApi, MockAgentMenuService, MockWorkspaceMenuService } from './mock-api';
import { AgentMenuService } from './agent-menu.service';
import { WorkspaceMenuService } from './workspace-menu.service';

function win(search: string, tauri: boolean) {
  const w: Record<string, unknown> = { location: { search } };
  if (tauri) w['__TAURI_INTERNALS__'] = {};
  return w as unknown as Window;
}

describe('api provider selection', () => {
  // As main.ts does before Angular boots.
  beforeAll(() => loadMockApi(win('?mock=1', false)));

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
    expect(createHmuxApi(win('', true))).toBeInstanceOf(HmuxApi);
    expect(createHmuxApi(win('', true))).not.toBeInstanceOf(MockHmuxApi);
    expect(createHmuxApi(win('?mock=1', false))).toBeInstanceOf(MockHmuxApi);
    expect(createAgentMenu(win('', true))).toBeInstanceOf(AgentMenuService);
    expect(createAgentMenu(win('?mock=1', false))).toBeInstanceOf(MockAgentMenuService);
    expect(createWorkspaceMenu(win('', true))).toBeInstanceOf(WorkspaceMenuService);
    expect(createWorkspaceMenu(win('?mock=1', false))).toBeInstanceOf(MockWorkspaceMenuService);
    expect(createLocalTransport(win('?mock=1', false))).toBeInstanceOf(MockTransport);
  });
});

describe('the local transport', () => {
  const ask = vi.mocked(invoke);
  // The app's own runtime, watched at the transport.
  let own: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    ask.mockReset();
    own = vi.spyOn(TauriTransport.prototype, 'call').mockResolvedValue('state');
  });
  afterEach(() => own.mockRestore());

  it('never asks for a server outside Tauri', () => {
    expect(createLocalTransport(win('', false))).toBeInstanceOf(TauriTransport);
    expect(ask).not.toHaveBeenCalled();
  });

  it('keeps the app runtime on null, with calls made before the answer', async () => {
    ask.mockImplementation(async () => null);
    const t = createLocalTransport(win('', true));
    await expect(t.call('get_state')).resolves.toBe('state');
    expect(ask.mock.calls.map((c) => c[0])).toEqual(['server_connection']);
    expect(own).toHaveBeenCalledWith('get_state', undefined);
  });

  it('treats a missing command as null', async () => {
    ask.mockImplementation(async () => {
      throw 'Command server_connection not found';
    });
    await expect(createLocalTransport(win('', true)).call('get_state')).resolves.toBe('state');
  });

  it('does not use the app runtime when the server is not there', async () => {
    ask.mockImplementation(async () => {
      throw 'no server';
    });
    await expect(createLocalTransport(win('', true)).call('get_state')).rejects.toBe('no server');
    expect(ask).toHaveBeenCalledTimes(1);
    expect(own).not.toHaveBeenCalled();
  });
});

describe('MockHmuxApi', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('has Home then three workspaces with mixed states', async () => {
    const s = await new MockHmuxApi().getState();
    expect(s.workspaces.map((w) => w.name)).toEqual(['Home', 'Remux', 'Scran', 'Census']);
    expect(s.workspaces.map((w) => !!w.isHome)).toEqual([true, false, false, false]);
    expect(s.selectedWorkspaceId).toBe('w1');
    const statuses = (i: number) => s.workspaces[i + 1].agents.map((a) => a.status);
    expect(statuses(0).filter((x) => x === 'needs_you').length).toBe(2);
    expect(new Set(statuses(0))).toEqual(new Set(['running', 'needs_you', 'done', 'stopped', 'idle']));
    // A needs-you in another project.
    expect(statuses(1)).toEqual(['done', 'needs_you']);
    expect(statuses(2)).toEqual(['running']);
    // Every agent has a status timestamp (the running timer); a1 is at 4:12.
    const all = s.workspaces.flatMap((w) => w.agents);
    expect(all.every((a) => typeof a.statusChangedMs === 'number')).toBe(true);
    expect(Date.now() - all.find((a) => a.id === 'a1')!.statusChangedMs!).toBe(252_000);
  });

  it('still mode freezes the status cycle', async () => {
    const api = new MockHmuxApi('full', true);
    const seen: string[] = [];
    await api.onAgentStatus((e) => seen.push(e.status));
    vi.advanceTimersByTime(20_000);
    expect(seen).toEqual([]);
  });

  it('workspace mutations mirror the backend', async () => {
    const api = new MockHmuxApi();
    const events: string[] = [];
    await api.onWorkspacesChanged(() => events.push('changed'));
    await api.onWorkspaceRemoved((e) => events.push(`removed ${e.workspaceId}`));
    await api.onAgentRemoved((e) => events.push(`agent ${e.agentId}`));
    // Dedupe by folder (trailing slash ignored), and a new folder gets its base name.
    const again = await api.createWorkspace('', '/Users/you/Development/scran/');
    expect(again.id).toBe('w2');
    const added = await api.createWorkspace('', (await api.pickFolder())!);
    expect(added.name).toMatch(/^project-/);
    expect((await api.getState()).selectedWorkspaceId).toBe(added.id);
    await api.renameWorkspace('w3', ' Census 2 ');
    // Home can't be renamed or removed, and a reorder always keeps it first.
    await expect(api.renameWorkspace('home', 'X')).rejects.toThrow("can't be renamed");
    await expect(api.removeWorkspace('home')).rejects.toThrow("can't be removed");
    await api.reorderWorkspaces(['w3', 'home', 'w1', 'w2', added.id]);
    await api.setFocusedAgent('a2');
    await api.selectWorkspace('w1');
    let s = await api.getState();
    expect(s.workspaces.map((w) => w.name)).toEqual(['Home', 'Census 2', 'Remux', 'Scran', added.name]);
    expect(s.workspaces[2].lastAgentId).toBe('a2');
    events.length = 0;
    await api.removeWorkspace('w1');
    s = await api.getState();
    expect(s.selectedWorkspaceId).toBe('w2');
    expect(events).toEqual([
      ...['a1', 'a2', 'a3', 'a4', 'a5', 'a6', 'a9', 'a10', 'a12', 'a13'].map((a) => `agent ${a}`),
      'removed w1',
      'changed',
    ]);
  });

  it('shell agents stream a shell session and are created as zsh', async () => {
    const api = new MockHmuxApi();
    const chunks: Uint8Array[] = [];
    const { gen } = await api.attachPane('a9', 100, 30, (b) => chunks.push(b));
    await vi.advanceTimersByTimeAsync(5000);
    const text = new TextDecoder().decode(new Uint8Array(chunks.flatMap((c) => Array.from(c))));
    expect(text).toContain('Last login');
    expect(text).not.toContain('Claude Code');
    await api.detachPane('a9', gen);
    const sh = await api.createAgent('w1', undefined, 'shell');
    expect(sh).toMatchObject({ name: 'zsh', kind: 'shell' });
    expect((await api.createAgent('w1')).kind).toBe('claude');
  });

  it('streams ANSI transcript bytes on attach', async () => {
    const api = new MockHmuxApi();
    const chunks: Uint8Array[] = [];
    const { gen } = await api.attachPane('a1', 100, 30, (b) => chunks.push(b));
    await vi.advanceTimersByTimeAsync(5000);
    const text = new TextDecoder().decode(new Uint8Array(chunks.flatMap((c) => Array.from(c))));
    expect(text).toContain('\x1b[');
    expect(text.length).toBeGreaterThan(200);
    await api.detachPane('a1', gen);
  });

  it('emits status changes over time', async () => {
    const api = new MockHmuxApi();
    const seen: string[] = [];
    const un = await api.onAgentStatus((e) => seen.push(e.status));
    await vi.advanceTimersByTimeAsync(10000);
    expect(seen.length).toBeGreaterThan(0);
    un();
  });

  it('mocks settings: validates, saves and emits settings-changed', async () => {
    const api = new MockHmuxApi();
    const seen: unknown[] = [];
    await api.onSettingsChanged((e) => seen.push(e));
    const s = await api.getSettings();
    expect(s).toEqual({ claudeArgs: '', banners: true, sound: true, alertSound: 'pop', fontSize: 13, hmuxStatusline: false, hmuxSkill: false, usageMeter: true, usageBackground: true, usagePollMins: 1, agentTeams: false, agentFolders: 'same', claudeMode: 'default', cursorMode: 'agent', codexMode: 'agent', grokMode: 'manual', autoCompact: true, autoCompactThreshold: 90, useDefaultSettings: true, theme: 'dark', themeDark: 'dark', themeLight: 'light', agentTabs: 'top' });
    const next = await api.updateSettings({ ...s, fontSize: 15 });
    expect(next.fontSize).toBe(15);
    expect((await api.getSettings()).fontSize).toBe(15);
    expect(seen).toEqual([next]);
    await expect(api.updateSettings({ ...s, fontSize: 30 })).rejects.toMatch(/font size/i);
    await expect(api.updateSettings({ ...s, claudeArgs: 'a\nb' })).rejects.toMatch(/newline/i);
    expect((await api.getSettings()).fontSize).toBe(15);
  });

  it('mocks hooks status', async () => {
    const api = new MockHmuxApi();
    expect(await api.hooksStatus()).toEqual({ installed: true, settingsPath: '/Users/you/.claude/settings.json' });
    expect((await api.reinstallHooks()).installed).toBe(true);
  });
});
