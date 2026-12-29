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

// Imported after the mocks with a fresh module cache: in a full run another
// spec may already have loaded the service against the real Tauri menu.
let WorkspaceMenuService: typeof import('./workspace-menu.service').WorkspaceMenuService;
beforeAll(async () => {
  vi.resetModules();
  ({ WorkspaceMenuService } = await import('./workspace-menu.service'));
});

const ws = (statuses: string[]) => ({
  id: 'w1',
  name: 'Remux',
  path: '/p',
  groups: [],
  agents: statuses.map((s, i) => ({ id: `a${i}`, name: `a${i}`, status: s })),
});

describe('WorkspaceMenuService', () => {
  beforeEach(() => {
    menu.popup.mockReset();
    menu.close.mockClear();
    ask.mockClear();
  });

  it('builds Rename, Reveal, separator, Remove and wires handlers', async () => {
    const calls: string[] = [];
    await new WorkspaceMenuService().open(ws([]), {
      rename: () => calls.push('rename'),
      reveal: () => calls.push('reveal'),
      remove: () => calls.push('remove'),
    });
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual([
      'Rename…',
      'Reveal in Finder',
      'Separator',
      'Remove Workspace…',
    ]);
    menu.items[0].action();
    menu.items[1].action();
    menu.items[3].action();
    expect(calls).toEqual(['rename', 'reveal', 'remove']);
    expect(menu.popup).toHaveBeenCalledTimes(1);
    expect(menu.close).toHaveBeenCalledTimes(1);
    for (const i of menu.items) expect(i.close).toHaveBeenCalledTimes(1);
  });

  it('offers Move Up / Move Down, greyed where it can go no further', async () => {
    const down = vi.fn();
    const noop = () => {};
    await new WorkspaceMenuService().open(ws([]), { rename: noop, reveal: noop, remove: noop, move: { up: null, down } });
    const item = (id: string) => menu.items.find((i) => i.id === id);
    expect(menu.items.map((i) => i.id ?? i.item)).toEqual(['rename', 'reveal', 'Separator', 'move-up', 'move-down', 'Separator', 'remove']);
    expect([item('move-up').enabled, item('move-down').enabled]).toEqual([false, true]);
    item('move-down').action();
    expect(down).toHaveBeenCalledTimes(1);
  });

  it('offers Add to / Remove from Favorites, on Home too', async () => {
    const favorite = vi.fn();
    const noop = () => {};
    const h = { rename: noop, reveal: noop, remove: noop, favorite };
    const text = () => menu.items.find((i) => i.id === 'favorite').text;
    await new WorkspaceMenuService().open(ws([]), h);
    expect(text()).toBe('Add to Favorites');
    await new WorkspaceMenuService().open({ ...ws([]), favorite: true, isHome: true }, h);
    expect(text()).toBe('Remove from Favorites');
    menu.items.find((i) => i.id === 'favorite').action();
    expect(favorite).toHaveBeenCalledTimes(1);
  });

  it('home menu offers Reveal only', async () => {
    const calls: string[] = [];
    await new WorkspaceMenuService().open({ ...ws([]), name: 'Home', isHome: true }, {
      rename: () => calls.push('rename'),
      reveal: () => calls.push('reveal'),
      remove: () => calls.push('remove'),
    });
    expect(menu.items.map((i) => i.id ?? i.item)).toEqual(['reveal']);
    menu.items[0].action();
    expect(calls).toEqual(['reveal']);
  });

  it('a remote workspace has no Reveal (its folder is on another machine)', async () => {
    const calls: string[] = [];
    await new WorkspaceMenuService().open({ ...ws([]), connectionId: 'r1' }, {
      rename: () => calls.push('rename'),
      reveal: () => calls.push('reveal'),
      remove: () => calls.push('remove'),
    });
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual(['Rename…', 'Separator', 'Remove Workspace…']);
  });

  it("a remote's Home has nothing to offer, so no menu opens", async () => {
    await new WorkspaceMenuService().open({ ...ws([]), isHome: true, connectionId: 'r1' }, {
      rename: () => {},
      reveal: () => {},
      remove: () => {},
    });
    expect(menu.popup).not.toHaveBeenCalled();
  });

  it('a plain folder can enable the board; a repo or an unknown one cannot', async () => {
    const calls: string[] = [];
    const h = {
      rename: () => {},
      reveal: () => {},
      remove: () => {},
      enableBoard: () => calls.push('enable'),
    };
    await new WorkspaceMenuService().open({ ...ws([]), isRepo: false }, h);
    expect(menu.items.map((i) => i.text ?? i.item)).toEqual([
      'Rename…',
      'Reveal in Finder',
      'Enable Board (git init)…',
      'Separator',
      'Remove Workspace…',
    ]);
    menu.items[2].action();
    expect(calls).toEqual(['enable']);
    for (const isRepo of [true, undefined]) {
      await new WorkspaceMenuService().open({ ...ws([]), isRepo }, h);
      expect(menu.items.map((i) => i.text ?? i.item)).not.toContain('Enable Board (git init)…');
    }
  });

  it('asks before turning a folder into a git repo, and says what that does', async () => {
    ask.mockResolvedValueOnce(false);
    const svc = new WorkspaceMenuService();
    expect(await svc.confirmGitInit({ ...ws([]), isRepo: false })).toBe(false);
    const msg = String(ask.mock.calls[0][0]);
    expect(msg).toContain('git init');
    expect(msg).toContain('Remux');
    expect(msg).toContain('first commit');
  });

  it('closes resources when popup fails', async () => {
    menu.popup.mockImplementationOnce(async () => {
      throw new Error('boom');
    });
    await expect(
      new WorkspaceMenuService().open(ws([]), { rename() {}, reveal() {}, remove() {} }),
    ).rejects.toThrow('boom');
    expect(menu.close).toHaveBeenCalledTimes(1);
  });

  it('confirm copy without the working suffix', async () => {
    const w = ws(['idle', 'done']);
    expect(await new WorkspaceMenuService().confirmRemove(w, w.agents)).toBe(true);
    expect(ask).toHaveBeenCalledWith(
      'Remove Remux from hmux? Its 2 agent(s) will be stopped. Files on disk are not touched.',
      expect.objectContaining({ kind: 'warning' }),
    );
  });

  it('confirm copy with the working suffix', async () => {
    const w = ws(['running', 'needs_you', 'idle']);
    await new WorkspaceMenuService().confirmRemove(w, w.agents);
    expect(ask).toHaveBeenCalledWith(
      'Remove Remux from hmux? Its 3 agent(s) will be stopped. Files on disk are not touched. 2 are still working.',
      expect.anything(),
    );
  });

  it('offers Link to a remote only for a local repo', async () => {
    const link = vi.fn();
    const handlers = { rename() {}, reveal() {}, remove() {}, link };
    const texts = async (over: object) => {
      await new WorkspaceMenuService().open({ ...ws([]), isRepo: true, ...over }, handlers);
      return menu.items.map((i) => i.text);
    };
    expect(await texts({})).toContain('Link to a remote…');
    menu.items.find((i) => i.text === 'Link to a remote…').action();
    expect(link).toHaveBeenCalled();
    expect(await texts({ isRepo: false })).not.toContain('Link to a remote…');
    expect(await texts({ connectionId: 'd' })).not.toContain('Link to a remote…');
    expect(await texts({ isHome: true })).not.toContain('Link to a remote…');
  });
});
