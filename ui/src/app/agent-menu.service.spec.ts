import { vi } from 'vitest';

const menu = vi.hoisted(() => ({
  items: [] as any[],
  popup: vi.fn(async () => {}),
  close: vi.fn(async () => {}),
}));
vi.mock('@tauri-apps/api/menu', () => ({
  Menu: {
    new: vi.fn(async (opts: { items: any[] }) => {
      menu.items = opts.items;
      return { popup: menu.popup, close: menu.close };
    }),
  },
  MenuItem: { new: vi.fn(async (opts: any) => ({ kind: 'item', close: vi.fn(async () => {}), ...opts })) },
  PredefinedMenuItem: {
    new: vi.fn(async (opts: any) => ({ kind: 'predefined', close: vi.fn(async () => {}), ...opts })),
  },
  CheckMenuItem: { new: vi.fn(async (opts: any) => ({ kind: 'check', close: vi.fn(async () => {}), ...opts })) },
  Submenu: { new: vi.fn(async (opts: any) => ({ kind: 'submenu', close: vi.fn(async () => {}), ...opts })) },
}));
const ask = vi.hoisted(() => vi.fn(async (..._a: unknown[]) => true));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask }));

// Imported after the mocks with a fresh module cache: in a full run another
// spec may already have loaded agent-menu.service against the real Tauri modules.
let AgentMenuService: typeof import('./agent-menu.service').AgentMenuService;
let agentMenuEntries: typeof import('./agent-menu.service').agentMenuEntries;
let modelMenuEntries: typeof import('./agent-menu.service').modelMenuEntries;
let jobMenuEntries: typeof import('./agent-menu.service').jobMenuEntries;
beforeAll(async () => {
  vi.resetModules();
  ({ AgentMenuService, agentMenuEntries, modelMenuEntries, jobMenuEntries } = await import('./agent-menu.service'));
  // The fresh module graph has its own model list: give it the mock Claude Code's.
  (await import('./model')).setClaudeModels((await import('./mock-api')).MOCK_CLAUDE_MODELS);
});
import { BUSY_HINT, MENU_MODEL_COUNT, MODELS } from './model';

const agent = { id: 'a1', name: 'agent 1', status: 'running' };

describe('AgentMenuService', () => {
  beforeEach(() => {
    menu.popup.mockReset();
    menu.close.mockClear();
    ask.mockClear();
  });

  it('a_simulators_menu_closes_or_shuts_down', async () => {
    const picked: string[] = [];
    await new AgentMenuService().showSim(false, (a) => picked.push(a));
    expect(menu.items.map((i) => [i.text, i.enabled])).toEqual([['Close Tab', true], ['Shut Down', false]]);
    menu.items[0].action();
    menu.items[1].action();
    expect(picked).toEqual(['close', 'shutdown']);
  });

  it('builds Rename, Restart, Stop, separator, Remove and pops it up', async () => {
    const picked: string[] = [];
    await new AgentMenuService().show(agent, (a) => picked.push(a));
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual([
      'Rename…',
      'Restart',
      'Stop',
      'Separator',
      'Remove Agent',
    ]);
    expect(menu.items[3].kind).toBe('predefined');
    expect(menu.popup).toHaveBeenCalledTimes(1);
    menu.items[4].action('remove');
    menu.items[0].action('rename');
    expect(picked).toEqual(['remove', 'rename']);
  });

  it('with close availability, adds Remove Tabs to the Left / Right / Other entries', async () => {
    const picked: string[] = [];
    await new AgentMenuService().show(agent, (a) => picked.push(a), undefined, { left: false, right: true, others: true });
    expect(menu.items.slice(5).map((i) => [i.text ?? i.item, i.enabled])).toEqual([
      ['Separator', undefined],
      ['Remove Tabs to the Left', false],
      ['Remove Tabs to the Right', true],
      ['Remove Other Tabs', true],
      ['Remove All Agents', true],
    ]);
    menu.items[7].action();
    menu.items[8].action();
    menu.items[9].action();
    expect(picked).toEqual(['close-right', 'close-others', 'close-agents']);
  });

  it('showMarked offers Remove N Tabs and Remove Other Tabs', async () => {
    const picked: string[] = [];
    await new AgentMenuService().showMarked(3, false, (a) => picked.push(a));
    expect(menu.items.map((i) => [i.text, i.enabled])).toEqual([
      ['Remove 3 Tabs', true],
      ['Remove Other Tabs', false],
    ]);
    menu.items[0].action();
    expect(picked).toEqual(['remove']);
  });

  it('confirmRemoveMany asks once for several tabs, and per-agent for one', async () => {
    await new AgentMenuService().confirmRemoveMany([agent, { ...agent, id: 'a2' }] as any);
    expect(ask).toHaveBeenLastCalledWith(expect.stringContaining('Remove 2 tabs?'), expect.objectContaining({ kind: 'warning' }));
    await new AgentMenuService().confirmRemoveMany([agent] as any);
    expect(ask).toHaveBeenLastCalledWith('Remove agent 1? Its Claude session will be stopped.', expect.anything());
  });

  it('closes the menu and its items after the popup, even when it fails', async () => {
    await new AgentMenuService().show(agent, () => {});
    expect(menu.close).toHaveBeenCalledTimes(1);
    for (const i of menu.items) expect(i.close).toHaveBeenCalledTimes(1);

    menu.close.mockClear();
    menu.popup.mockImplementationOnce(async () => {
      throw new Error('no window');
    });
    await expect(new AgentMenuService().show(agent, () => {})).rejects.toThrow('no window');
    expect(menu.close).toHaveBeenCalledTimes(1);
    for (const i of menu.items) expect(i.close).toHaveBeenCalledTimes(1);
  });

  it('disables Stop for a stopped agent', () => {
    const stop = (s: string) =>
      agentMenuEntries({ ...agent, status: s }).find((e) => e?.action === 'stop')!;
    expect(stop('stopped').enabled).toBe(false);
    expect(stop('idle').enabled).toBe(true);
  });

  it('confirmRemove asks a native warning dialog', async () => {
    expect(await new AgentMenuService().confirmRemove(agent)).toBe(true);
    expect(ask).toHaveBeenCalledWith(
      'Remove agent 1? Its Claude session will be stopped.',
      expect.objectContaining({ kind: 'warning' }),
    );
  });

  it('confirmRemove words a shell agent as closing its shell', async () => {
    await new AgentMenuService().confirmRemove({ ...agent, name: 'zsh', kind: 'shell' });
    expect(ask).toHaveBeenCalledWith('Remove zsh? Its shell will be closed.', expect.anything());
  });

  it('only a teammate has a Character menu, its job checked', () => {
    expect(jobMenuEntries(agent)).toBeNull();
    const entries = jobMenuEntries({ ...agent, name: 'ui', teammate: true })!;
    expect(entries.map((e) => e.label)).toEqual(['Frontend', 'Backend', 'Tests', 'Docs', 'Security', 'DevOps', 'Design', 'Data', 'Plain']);
    expect(entries.filter((e) => e.checked).map((e) => e.job)).toEqual(['frontend']);
    expect(jobMenuEntries({ ...agent, name: 'ui', teammate: true, job: 'data' })!.filter((e) => e.checked).map((e) => e.job)).toEqual(['data']);
  });

  it('a teammate gets Character ▸ after Restart; picking calls back and the items are closed', async () => {
    const picked: string[] = [];
    await new AgentMenuService().show({ ...agent, kind: 'shell', teammate: true }, () => {}, undefined, undefined, (j) => picked.push(j));
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual(['Rename…', 'Restart', 'Character', 'Stop', 'Separator', 'Remove Agent']);
    const sub = menu.items[2];
    sub.items[3].action();
    expect(picked).toEqual(['docs']);
    for (const i of sub.items) expect(i.close).toHaveBeenCalledTimes(1);
    expect(sub.close).toHaveBeenCalledTimes(1);
  });

  it('Character ▸ ends with New Character when that is handled', async () => {
    const onLook = vi.fn();
    await new AgentMenuService().show({ ...agent, kind: 'shell', teammate: true }, () => {}, undefined, undefined, () => {}, onLook);
    const last = menu.items[2].items.at(-1)!;
    expect(last.text).toBe('New Character');
    last.action();
    expect(onLook).toHaveBeenCalledTimes(1);
  });

  it('with a model handler, a Claude tab gets Model ▸ after Restart; picking calls back', async () => {
    const picked: string[] = [];
    const idle = { ...agent, status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5', modelChoice: 'claude-opus-5-5' };
    await new AgentMenuService().show(idle, () => {}, (c) => picked.push(c.value));
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual([
      'Rename…',
      'Restart',
      'Model',
      'Stop',
      'Separator',
      'Remove Agent',
    ]);
    const sub = menu.items[2];
    expect(sub.kind).toBe('submenu');
    expect(sub.items.map((i: any) => [i.text, i.enabled, i.checked])).toEqual([
      ['Default (recommended)', true, false],
      ['Opus 5.5', true, true],
      ['Fable 5.2', true, false],
      ['Sonnet 5.5', true, false],
      ['Haiku 5.5', true, false],
    ]);
    // The picker's list, cut to the top few.
    expect(sub.items.map((i: any) => i.id)).toEqual(MODELS().slice(0, MENU_MODEL_COUNT).map((m) => `model-${m.value}`));
    sub.items[3].action();
    expect(picked).toEqual(['claude-sonnet-5-5']);
    // Submenu children are closed too.
    for (const i of sub.items) expect(i.close).toHaveBeenCalledTimes(1);
    expect(sub.close).toHaveBeenCalledTimes(1);
  });

  it('the check is on the choice: Default when the agent chose none', () => {
    const onDefault = { ...agent, status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' };
    expect(modelMenuEntries(onDefault)!.filter((m) => m.checked).map((m) => m.choice.value)).toEqual(['default']);
  });

  it('a busy agent gets disabled model items and the hint', async () => {
    await new AgentMenuService().show(agent, () => {}, () => {});
    const sub = menu.items.find((i) => i.kind === 'submenu');
    expect(sub.items.slice(0, MENU_MODEL_COUNT).every((i: any) => i.enabled === false)).toBe(true);
    expect(sub.items.at(-1)).toMatchObject({ text: BUSY_HINT, enabled: false });
  });

  it('plain Terminals and callers without a handler get no Model submenu', async () => {
    expect(modelMenuEntries({ ...agent, kind: 'shell' })).toBeNull();
    expect(modelMenuEntries({ ...agent, kind: 'shell', claudeActive: true } as never)).not.toBeNull();
    await new AgentMenuService().show({ ...agent, kind: 'shell' }, () => {}, () => {});
    expect(menu.items.some((i) => i.kind === 'submenu')).toBe(false);
    await new AgentMenuService().show(agent, () => {});
    expect(menu.items.some((i) => i.kind === 'submenu')).toBe(false);
  });
});
