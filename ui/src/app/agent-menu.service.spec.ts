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
}));
const ask = vi.hoisted(() => vi.fn(async (..._a: unknown[]) => true));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask }));

import { AgentMenuService, agentMenuEntries } from './agent-menu.service';

const agent = { id: 'a1', name: 'agent 1', status: 'running' };

describe('AgentMenuService', () => {
  beforeEach(() => {
    menu.popup.mockReset();
    menu.close.mockClear();
    ask.mockClear();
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

  it('showNew offers Claude Code and Terminal with their shortcuts, then closes', async () => {
    const picked: string[] = [];
    await new AgentMenuService().showNew((k) => picked.push(k));
    expect(menu.items.map((i) => [i.text, i.accelerator])).toEqual([
      ['Claude Code', 'CmdOrCtrl+T'],
      ['Terminal', 'CmdOrCtrl+Shift+T'],
    ]);
    expect(menu.popup).toHaveBeenCalledTimes(1);
    menu.items[1].action();
    menu.items[0].action();
    expect(picked).toEqual(['shell', 'claude']);
    expect(menu.close).toHaveBeenCalledTimes(1);
    for (const i of menu.items) expect(i.close).toHaveBeenCalledTimes(1);
  });
});
