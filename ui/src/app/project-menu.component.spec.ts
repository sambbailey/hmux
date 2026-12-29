import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { ProjectMenuComponent, RemoteChip } from './project-menu.component';
import { WorkspaceDto } from './api.service';

const ws = (id: string, name: string, statuses: string[]): WorkspaceDto => ({ groups: [],
  id,
  name,
  path: `/Users/me/dev/${id}`,
  agents: statuses.map((s, i) => ({ id: `${id}-${i}`, name: `a${i}`, status: s })),
});

@Component({
  imports: [ProjectMenuComponent],
  template: `<hmx-project-menu
    [workspaces]="wss()"
    [selectedId]="sel()"
    [remotes]="remotes()"
    (select)="selected.push($event)"
    (add)="adds = adds + 1; addedOn.push($event)"
    (contextMenu)="menus.push($event)"
    (reorder)="orders.push($event)"
    (favorite)="starred.push($event.id)"
    [overviewOpen]="overviewOpen()"
    (overview)="overviews = overviews + 1"
  />`,
})
class Host {
  wss = signal([
    ws('w1', 'Remux', ['needs_you', 'needs_you', 'running']),
    ws('w2', 'Scran', ['done']),
    ws('w3', 'Census', ['running']),
    ws('w4', 'Quiet', ['idle']),
  ]);
  sel = signal<string | null>('w2');
  remotes = signal<RemoteChip[]>([]);
  addedOn: (string | null)[] = [];
  selected: string[] = [];
  menus: WorkspaceDto[] = [];
  orders: string[][] = [];
  starred: string[] = [];
  overviewOpen = signal(false);
  overviews = 0;
  adds = 0;
}

/** The section headings' words, without the Reorder button. */
const heads = (el: HTMLElement) =>
  [...el.querySelectorAll('.panel .head')].map((h) => h.textContent!.replace(/Reorder\s*$/, '').trim());

async function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const trigger = () => el.querySelector<HTMLButtonElement>('.trigger')!;
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.panel .row:not(.add)'));
  const open = async () => {
    trigger().click();
    f.detectChanges();
    await f.whenStable();
  };
  const key = async (k: string) => {
    panel()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    f.detectChanges();
    await f.whenStable();
  };
  const search = () => el.querySelector<HTMLInputElement>('.search')!;
  const type = async (q: string) => {
    search().value = q;
    search().dispatchEvent(new Event('input', { bubbles: true }));
    f.detectChanges();
    await f.whenStable();
  };
  const names = () => rows().map((r) => r.querySelector('.name')!.textContent);
  return { f, el, trigger, panel, rows, open, key, search, type, names, host: f.componentInstance };
}

describe('ProjectMenuComponent', () => {
  it('home row shows house tile and separator', async () => {
    const { f, el, rows, open, host } = await setup();
    host.wss.set([{ ...ws('h', 'Home', []), isHome: true }, ws('w1', 'Remux', [])]);
    f.detectChanges();
    await open();
    const [home, remux] = rows();
    const tile = home.querySelector('.tile')!;
    expect(tile.classList).toContain('home');
    expect(tile.querySelector('svg')).toBeTruthy();
    expect(tile.textContent!.trim()).toBe('');
    expect(home.nextElementSibling?.classList).toContain('home-sep');
    expect(remux.querySelector('.tile')!.textContent!.trim()).toBe('Re');
    expect(el.querySelectorAll('.home-sep').length).toBe(1);
  });

  it('home alone has no home separator', async () => {
    const { f, el, open, host } = await setup();
    host.wss.set([{ ...ws('h', 'Home', []), isHome: true }]);
    f.detectChanges();
    await open();
    expect(el.querySelector('.home-sep')).toBeNull();
  });

  it('shows the current project name on a closed trigger', async () => {
    const { trigger, panel } = await setup();
    expect(trigger().querySelector('.current')!.textContent).toBe('Scran');
    expect(trigger().getAttribute('aria-expanded')).toBe('false');
    expect(panel()).toBeNull();
  });

  it('flags another project needing you on the trigger', async () => {
    const { f, trigger, host } = await setup();
    expect(trigger().querySelector('.attn')).toBeTruthy();
    host.sel.set('w1');
    f.detectChanges();
    expect(trigger().querySelector('.attn')).toBeNull();
  });

  it('lists projects with initials, tilded path, state and ⌥⌘N hints', async () => {
    const { open, rows, panel, trigger } = await setup();
    await open();
    expect(trigger().getAttribute('aria-expanded')).toBe('true');
    expect(panel()!.querySelector('[role=listbox]')!.getAttribute('aria-label')).toBe('Workspaces');
    expect(rows().map((r) => r.querySelector('.tile')!.textContent!.trim())).toEqual(['Re', 'Sc', 'Ce', 'Qu']);
    // a busy row says its status where the path goes, and keeps the path in the tooltip
    expect(rows()[0].querySelector('.path')).toBeNull();
    expect(rows()[0].title).toBe('~/dev/w1');
    expect(rows()[3].querySelector('.path')!.textContent!.trim()).toBe('~/dev/w4');
    expect(rows()[3].title).toBe('');
    expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌥⌘1', '⌥⌘2', '⌥⌘3', '⌥⌘4']);
    expect(rows()[0].dataset['state']).toBe('needs_you');
    expect(rows()[0].querySelector('.status .first')!.textContent!.trim()).toBe('2 need you');
    expect(rows()[0].querySelector('.status .first')!.classList).toContain('needs');
    expect(rows()[1].querySelector('.done')).toBeTruthy();
    expect(rows()[1].querySelector('.status')!.textContent!.trim()).toBe('Done');
    expect(rows()[2].querySelector('.working')).toBeTruthy();
    expect(rows()[2].querySelector('.status')!.textContent!.trim()).toBe('Running');
    expect(rows()[3].querySelector('.status')).toBeNull();
    expect(rows()[0].getAttribute('aria-label')).toBe('Remux, 2 need you, 1 running');
  });

  it('says how many tabs still run under a finished or needs-you status', async () => {
    const { f, open, rows, host } = await setup();
    host.wss.set([
      ws('n', 'Needs', ['needs_you', 'running']),
      ws('d', 'Mixed', ['done', 'running', 'running', 'running']),
      ws('o', 'Only', ['done']),
      ws('r', 'Run', ['running', 'running']),
    ]);
    f.detectChanges();
    await open();
    const lines = (i: number) => [...rows()[i].querySelectorAll('.status .part')].map((p) => p.textContent!.trim());
    expect(lines(0)).toEqual(['1 needs you', '1 running']);
    expect(lines(1)).toEqual(['Done', '3 running']);
    expect(lines(2)).toEqual(['Done']);
    expect(lines(3)).toEqual(['Running']);
    expect(rows()[1].querySelector('.sdot.done')).toBeTruthy();
    expect(rows()[1].querySelector('.sdot.working')).toBeTruthy();
    expect(rows()[1].getAttribute('aria-label')).toBe('Mixed, done, 3 running');
  });

  it('counts main agents only, but a subagent that needs you still shows', async () => {
    const { f, open, rows, host } = await setup();
    const sub = (id: string, parentId: string, status: string) => ({ id, name: id, status, parentId });
    const add = (w: WorkspaceDto, ...subs: WorkspaceDto['agents']) => ({ ...w, agents: [...w.agents, ...subs] });
    host.wss.set([
      add(ws('a', 'Subs', ['running', 'running']), sub('s1', 'a-0', 'running'), sub('s2', 'a-0', 'done')),
      add(ws('b', 'Mixed', ['done', 'running']), sub('s3', 'b-1', 'running')),
      add(ws('c', 'Asks', ['running']), sub('s4', 'c-0', 'needs_you')),
      add(ws('d', 'Orphan', ['idle']), sub('s5', 'gone', 'running')),
      add(ws('e', 'Read', ['idle']), sub('s6', 'e-0', 'done')),
    ].map((w) => ({ ...w, favorite: true })));
    f.detectChanges();
    await open();
    const lines = (i: number) => [...rows()[i].querySelectorAll('.status .part')].map((p) => p.textContent!.trim());
    expect(lines(0)).toEqual(['Running']);
    expect(lines(1)).toEqual(['Done', '1 running']);
    expect(lines(2)).toEqual(['1 needs you', '1 running']);
    expect(lines(3)).toEqual(['Running']);
    expect(lines(4)).toEqual([]);
  });

  it('marks the current project in words and starts the keyboard on the most urgent', async () => {
    const { open, rows } = await setup();
    await open();
    expect(rows().map((r) => r.classList.contains('current'))).toEqual([false, true, false, false]);
    expect(rows()[1].getAttribute('aria-selected')).toBe('true');
    expect(rows()[1].querySelector('.cur')!.textContent).toBe('current');
    expect(rows()[0].classList).toContain('active');
  });

  it('starts the keyboard on the current project when none is active', async () => {
    const { f, open, rows, host } = await setup();
    host.wss.set([ws('w1', 'A', []), ws('w2', 'B', ['idle'])]);
    f.detectChanges();
    await open();
    expect(rows()[1].classList).toContain('active');
  });

  it('lists active projects first under Active, as ⌘K: needs you, done, running, newest first', async () => {
    const { f, el, open, rows, host } = await setup();
    const now = Date.now();
    const at = (w: WorkspaceDto, ms: number): WorkspaceDto => ({ ...w, agents: w.agents.map((a) => ({ ...a, statusChangedMs: ms })) });
    host.wss.set([
      ws('q', 'Quiet', ['idle']),
      at(ws('r', 'Run', ['running']), now - 1_000),
      at(ws('d1', 'OldDone', ['done']), now - 20 * 60_000),
      at(ws('d2', 'NewDone', ['done']), now - 2 * 60_000),
      ws('n', 'Needs', ['needs_you', 'done']),
    ]);
    f.detectChanges();
    await open();
    expect(rows().map((r) => r.querySelector('.tile')!.textContent!.trim())).toEqual(['Ne', 'Ne', 'Ol', 'Ru', 'Qu']);
    expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌥⌘5', '⌥⌘4', '⌥⌘3', '⌥⌘2', '⌥⌘1']);
    expect(rows()[0].querySelector('.status')!.textContent!.trim()).toBe('1 needs you');
    expect(rows()[1].querySelector('.status')!.textContent!.trim()).toBe('Done · 2m ago');
    expect(heads(el)).toEqual(['Active', 'Workspaces']);
    expect(rows()[4].previousElementSibling!.textContent!.trim().replace(/\s*Reorder$/, '')).toBe('Workspaces');
  });

  it('a tab that finished over an hour ago is quiet, not Active', async () => {
    const { f, el, open, rows, host } = await setup();
    const old = (w: WorkspaceDto): WorkspaceDto => ({ ...w, agents: w.agents.map((x) => ({ ...x, statusChangedMs: Date.now() - 11 * 86_400_000 })) });
    host.wss.set([old(ws('d', 'Stale', ['done'])), ws('i', 'Idle', ['idle'])]);
    f.detectChanges();
    await open();
    expect(rows().every((r) => !r.querySelector('.status'))).toBe(true);
    expect(heads(el)).toEqual(['Workspaces']);
  });

  it('keeps one Workspaces heading when nothing is active', async () => {
    const { f, el, open, host } = await setup();
    host.wss.set([ws('w1', 'A', []), ws('w2', 'B', ['idle'])]);
    f.detectChanges();
    await open();
    expect(heads(el)).toEqual(['Workspaces']);
  });

  it('click selects and closes', async () => {
    const { f, open, rows, panel, host } = await setup();
    await open();
    rows()[2].click();
    f.detectChanges();
    expect(host.selected).toEqual(['w3']);
    expect(panel()).toBeNull();
  });

  it('arrows move, Enter picks, wrapping through "Add workspace…"', async () => {
    const { open, key, rows, el, host } = await setup();
    await open();
    await key('ArrowDown');
    expect(rows()[1].classList).toContain('active');
    await key('ArrowUp');
    expect(rows()[0].classList).toContain('active');
    await key('ArrowUp');
    expect(el.querySelector('.overview')!.classList).toContain('active');
    await key('ArrowUp'); // wraps to "Add workspace…"
    expect(el.querySelector('.row.add')!.classList).toContain('active');
    await key('Enter');
    expect(host.adds).toBe(1);
    await open();
    await key('ArrowDown');
    await key('Enter');
    expect(host.selected).toEqual(['w2']);
  });

  it('Esc closes and returns focus to the trigger', async () => {
    const { open, key, panel, trigger } = await setup();
    await open();
    expect(document.activeElement).toBe(panel()!.querySelector('.search'));
    await key('Escape');
    expect(panel()).toBeNull();
    expect(document.activeElement).toBe(trigger());
  });

  it('a click outside closes', async () => {
    const { f, open, panel } = await setup();
    await open();
    document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    f.detectChanges();
    expect(panel()).toBeNull();
  });

  it('right-click and … emit contextMenu; Add workspace emits add', async () => {
    const { f, open, rows, el, host } = await setup();
    await open();
    const ev = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    rows()[0].dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    rows()[3].querySelector<HTMLButtonElement>('.more')!.click();
    f.detectChanges();
    expect(host.menus.map((w) => w.id)).toEqual(['w1', 'w4']);
    expect(host.selected).toEqual([]);
    el.querySelector<HTMLElement>('.row.add')!.click();
    expect(host.adds).toBe(1);
  });

  it('favorites stay on top in saved order, whatever their state, and leave the other sections', async () => {
    const { f, el, open, names, rows, host } = await setup();
    host.wss.update((l) => l.map((w) => (w.id === 'w4' || w.id === 'w3' ? { ...w, favorite: true } : w)));
    f.detectChanges();
    await open();
    expect(heads(el)).toEqual(['Favorites', 'Active']);
    expect(names()).toEqual(['Census', 'Quiet', 'Remux', 'Scran']);
    expect(rows()[0].querySelector('.status')!.textContent).toContain('Running');
    expect(rows()[2].classList).toContain('active'); // the keyboard starts on what needs you most
    expect(rows()[0].querySelector('.star')!.getAttribute('aria-pressed')).toBe('true');
  });

  it('with only quiet favorites the rest keep their Workspaces heading', async () => {
    const { f, el, open, names, host } = await setup();
    host.wss.set([ws('a', 'A', []), { ...ws('b', 'B', []), favorite: true }]);
    f.detectChanges();
    await open();
    expect(heads(el)).toEqual(['Favorites', 'Workspaces']);
    expect(names()).toEqual(['B', 'A']);
  });

  it('the star emits favorite without picking the row', async () => {
    const { open, rows, host, panel } = await setup();
    await open();
    rows()[1].querySelector<HTMLButtonElement>('.star')!.click();
    expect(host.starred).toEqual(['w2']);
    expect(host.selected).toEqual([]);
    expect(panel()).toBeTruthy();
  });

  describe('reorder mode', () => {
    async function ordering() {
      const s = await setup();
      s.host.wss.set([{ ...ws('h', 'Home', []), isHome: true }, ...s.host.wss()]);
      s.f.detectChanges();
      await s.open();
      s.el.querySelector<HTMLButtonElement>('.reorder')!.click();
      s.f.detectChanges();
      await s.f.whenStable();
      const list = () => s.el.querySelector<HTMLElement>('hmx-workspace-order .list');
      const press = async (k: string, altKey = false) => {
        list()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, altKey, bubbles: true, cancelable: true }));
        s.f.detectChanges();
        await s.f.whenStable();
      };
      // jsdom has no layout: 44px rows from the top.
      const layout = () =>
        s.rows().forEach((r, i) => (r.getBoundingClientRect = () => ({ top: i * 44, height: 44, bottom: i * 44 + 44 }) as DOMRect));
      const point = async (type: string, y: number, on: EventTarget = window) => {
        on.dispatchEvent(new MouseEvent(type, { clientY: y, bubbles: true, button: 0 }));
        s.f.detectChanges();
        await s.f.whenStable();
      };
      return { ...s, list, press, layout, point };
    }

    it('lists every workspace in saved order, Active ones too, and Done goes back', async () => {
      const { names, el, f, search } = await ordering();
      expect(names()).toEqual(['Home', 'Remux', 'Scran', 'Census', 'Quiet']);
      expect(search()).toBeNull();
      el.querySelector<HTMLButtonElement>('hmx-workspace-order button')!.click();
      f.detectChanges();
      await f.whenStable();
      expect(search()).toBeTruthy();
    });

    it('dragging a row to a gap sends the new order', async () => {
      const { rows, layout, point, host, el } = await ordering();
      layout();
      await point('pointerdown', 4 * 44 + 10, rows()[4]);
      await point('pointermove', 44 + 5);
      expect(el.querySelector('.lift .name')!.textContent).toBe('Quiet');
      expect(rows()[1].classList).toContain('before');
      await point('pointerup', 44 + 5);
      expect(host.orders).toEqual([['h', 'w4', 'w1', 'w2', 'w3']]);
      expect(el.querySelector('.lift')).toBeNull();
    });

    it('above Home lands just under it; Home itself does not drag', async () => {
      const { rows, layout, point, host, el } = await ordering();
      layout();
      await point('pointerdown', 2 * 44 + 10, rows()[2]);
      await point('pointermove', 1);
      await point('pointerup', 1);
      expect(host.orders).toEqual([['h', 'w2', 'w1', 'w3', 'w4']]);
      await point('pointerdown', 10, rows()[0]);
      await point('pointermove', 100);
      expect(el.querySelector('.lift')).toBeNull();
      await point('pointerup', 100);
      expect(host.orders.length).toBe(1);
    });

    it('Esc drops the drag but not the mode; a click moves nothing', async () => {
      const { rows, layout, point, host, el, list } = await ordering();
      layout();
      await point('pointerdown', 54, rows()[1]);
      await point('pointermove', 200);
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));
      await point('pointerup', 200);
      expect(el.querySelector('.lift')).toBeNull();
      expect(list()).toBeTruthy();
      await point('pointerdown', 54, rows()[1]);
      await point('pointerup', 54);
      expect(host.orders).toEqual([]);
    });

    it('⌥↓ moves the highlighted workspace, and Esc leaves the mode, not the menu', async () => {
      const { press, host, list, panel } = await ordering();
      await press('ArrowDown', true); // starts on the current one, Scran
      expect(host.orders).toEqual([['h', 'w1', 'w3', 'w2', 'w4']]);
      await press('Escape');
      expect(list()).toBeNull();
      expect(panel()).toBeTruthy();
    });

    it('is not offered while searching or with nothing to reorder', async () => {
      const { f, el, open, type, host } = await setup();
      await open();
      expect(el.querySelectorAll('.reorder').length).toBe(1);
      await type('re');
      expect(el.querySelector('.reorder')).toBeNull();
      await type('');
      host.wss.set([ws('w1', 'Remux', [])]);
      f.detectChanges();
      expect(el.querySelector('.reorder')).toBeNull();
    });
  });

  it('identity hues render through --ident-strength so Light/Nord can soften them', () => {
    const css = (ProjectMenuComponent as unknown as { ɵcmp: { styles: string[] } }).ɵcmp.styles.join('').replaceAll('%NS%', '').replace(/\s+/g, ' ');
    expect(css).toContain('color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text))');
  });

  describe('search', () => {
    it('filters by name, drops the headings, marks the match and picks the first on Enter', async () => {
      const { el, open, type, names, rows, key, host } = await setup();
      await open();
      await type('CE');
      expect(names()).toEqual(['Census']);
      expect(rows()[0].querySelector('mark')!.textContent).toBe('Ce');
      expect(rows()[0].querySelector('.hint')!.textContent).toBe('⌥⌘3');
      expect(el.querySelector('.panel .head')).toBeNull();
      expect(rows()[0].classList).toContain('active');
      await key('Enter');
      expect(host.selected).toEqual(['w3']);
    });

    it('matches the path too, name matches first, and needs every word', async () => {
      const { f, open, type, names, host } = await setup();
      host.wss.set([ws('api-old', 'Legacy', []), ws('w2', 'My api', [])]);
      f.detectChanges();
      await open();
      await type('api');
      expect(names()).toEqual(['My api', 'Legacy']);
      await type('api leg');
      expect(names()).toEqual(['Legacy']);
    });

    it('matches the machine and names it on the row', async () => {
      const { f, open, type, names, rows, host } = await setup();
      host.remotes.set([{ id: 'r1', name: 'Box', state: 'connected' }]);
      host.wss.set([ws('w1', 'Local', []), { ...ws('w2', 'Far', []), connectionId: 'r1' }]);
      f.detectChanges();
      await open();
      await type('box');
      expect(names()).toEqual(['Far']);
      expect(rows()[0].querySelector('.on')!.textContent).toBe('Box');
    });

    it('with no match says so, keeps Add workspace, and Enter does nothing until an arrow', async () => {
      const { el, open, type, key, rows, panel, host } = await setup();
      await open();
      await type('zzz');
      expect(rows()).toEqual([]);
      expect(el.querySelector('.none')!.textContent).toBe('No workspaces match “zzz”');
      expect(el.querySelector('.row.add')).toBeTruthy();
      await key('Enter');
      expect(host.adds).toBe(0);
      expect(panel()).toBeTruthy();
      await key('ArrowDown');
      await key('Enter');
      expect(host.adds).toBe(1);
    });

    it('Esc clears the search, then closes; reopening starts empty', async () => {
      const { open, type, key, panel, search, rows } = await setup();
      await open();
      await type('ce');
      await key('Escape');
      expect(search().value).toBe('');
      expect(rows().length).toBe(4);
      await key('Escape');
      expect(panel()).toBeNull();
      await open();
      await type('ce');
      rows()[0].click();
      await open();
      expect(search().value).toBe('');
      expect(rows().length).toBe(4);
    });

    it('Space types instead of picking', async () => {
      const { open, key, panel, host } = await setup();
      await open();
      await key(' ');
      expect(panel()).toBeTruthy();
      expect(host.selected).toEqual([]);
    });
  });

  describe('remotes and folders', () => {
    it('groups projects by machine, this computer first, with a header per machine', async () => {
      const { f, el, rows, open, host } = await setup();
      host.remotes.set([{ id: 'r1', name: 'Box', state: 'reconnecting' }]);
      host.wss.set([
        { ...ws('w1', 'Far', []), connectionId: 'r1' },
        ws('w2', 'Local', []),
      ]);
      f.detectChanges();
      await open();
      expect(rows().map((r) => r.getAttribute('aria-label'))).toEqual(['Local, quiet', 'Far, quiet']);
      const heads = [...el.querySelectorAll('.ghead')];
      expect(heads.map((h) => h.textContent!.trim())).toEqual(['This computer', 'Box']);
      expect(heads[1].querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('reconnecting');
      // shortcut hints follow workspace order, not the grouped order
      expect(rows().map((r) => r.querySelector('.hint')!.textContent)).toEqual(['⌥⌘2', '⌥⌘1']);
    });

    describe('a remote whose only workspace is active', () => {
      const far = (o: Partial<WorkspaceDto> = {}) => ({ ...ws('far', 'Home', ['running']), connectionId: 'r1', ...o });
      const start = async (sel: string, remote = far()) => {
        const s = await setup();
        s.host.remotes.set([{ id: 'r1', name: 'Box', state: 'connected' }]);
        s.host.wss.set([ws('w1', 'Local', []), remote]);
        s.host.sel.set(sel);
        s.f.detectChanges();
        await s.open();
        return s;
      };
      const machines = (rows: HTMLElement[]) => rows.map((r) => r.querySelector('.on')?.textContent ?? null);

      it('keeps its heading, above this computer while it is current', async () => {
        const { el, rows, names } = await start('far');
        expect(heads(el)).toEqual(['Active', 'Box', 'This computer']);
        expect(names()).toEqual(['Home', 'Home', 'Local']);
        expect(machines(rows())).toEqual(['Box', null, null]);
        expect(rows()[0].getAttribute('aria-label')).toBe('Home on Box, working');
      });

      it('sits after this computer while a local workspace is current', async () => {
        const { el, names } = await start('w1');
        expect(heads(el)).toEqual(['Active', 'This computer', 'Box']);
        expect(names()).toEqual(['Home', 'Local', 'Home']);
      });

      it('names the machine on a favorite and keeps the heading', async () => {
        const { el, rows } = await start('w1', far({ favorite: true, agents: [] }));
        expect(heads(el)).toEqual(['Favorites', 'This computer', 'Box']);
        expect(machines(rows())).toEqual(['Box', null, null]);
      });

      it('is found once by search, and both rows pick it', async () => {
        const { type, names, rows, open, host } = await start('far');
        await type('box');
        expect(names()).toEqual(['Home']);
        await type('');
        rows()[1].click();
        await open();
        rows()[0].click();
        expect(host.selected).toEqual(['far', 'far']);
      });
    });

    it('marks a remote current project with its machine and link state', async () => {
      const { f, trigger, host } = await setup();
      host.remotes.set([{ id: 'r1', name: 'devbox', state: 'connected' }]);
      host.wss.set([{ ...ws('w1', 'Home', []), connectionId: 'r1' }]);
      host.sel.set('w1');
      f.detectChanges();
      await f.whenStable();
      expect(trigger().querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('connected');
      expect(trigger().querySelector('.machine')!.textContent!.trim()).toBe('devbox');
      expect(trigger().getAttribute('aria-label')).toBe('Switch workspace, current Home on devbox (connected)');
      expect(trigger().title).toBe('Home on devbox (connected). Switch workspace (⌥⌘1–9)');

      host.remotes.set([{ id: 'r1', name: 'devbox2', state: 'reconnecting' }]);
      f.detectChanges();
      await f.whenStable();
      expect(trigger().querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('reconnecting');
      expect(trigger().querySelector('.machine')!.textContent!.trim()).toBe('devbox2');
      expect(trigger().getAttribute('aria-label')).toBe('Switch workspace, current Home on devbox2 (reconnecting)');

      host.remotes.set([{ id: 'r1', name: 'devbox2', state: 'offline' }]);
      f.detectChanges();
      await f.whenStable();
      expect(trigger().querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('offline');
      expect(trigger().title).toBe('Home on devbox2 (offline). Switch workspace (⌥⌘1–9)');
    });

    it('leaves a local current project unmarked', async () => {
      const { f, trigger, host } = await setup();
      host.remotes.set([{ id: 'r1', name: 'devbox', state: 'connected' }]);
      host.wss.set([ws('w1', 'Home', []), { ...ws('w2', 'Far', []), connectionId: 'r1' }]);
      host.sel.set('w1');
      f.detectChanges();
      await f.whenStable();
      expect(trigger().querySelector('.hmx-conn-dot')).toBeNull();
      expect(trigger().querySelector('.machine')).toBeNull();
      expect(trigger().getAttribute('aria-label')).toBe('Switch workspace, current Home');
      expect(trigger().title).toBe('Switch workspace (⌥⌘1–9)');
    });

    it('treats a project on a removed remote as unmarked', async () => {
      const { f, trigger, host } = await setup();
      host.wss.set([{ ...ws('w1', 'Home', []), connectionId: 'gone' }]);
      host.sel.set('w1');
      f.detectChanges();
      await f.whenStable();
      expect(trigger().querySelector('.hmx-conn-dot')).toBeNull();
      expect(trigger().querySelector('.machine')).toBeNull();
    });

    it('shows no machine headers with no remote projects', async () => {
      const { f, el, open, host } = await setup();
      host.remotes.set([{ id: 'r1', name: 'Box', state: 'connected' }]);
      host.wss.set([ws('w1', 'Local', [])]);
      f.detectChanges();
      await open();
      expect(el.querySelectorAll('.ghead').length).toBe(0);
    });

    it('marks a repo and a plain folder, and says nothing when the backend did not', async () => {
      const { f, rows, open, host } = await setup();
      host.wss.set([
        { ...ws('w1', 'Repo', []), isRepo: true },
        { ...ws('w2', 'Folder', []), isRepo: false },
        ws('w3', 'Unknown', []),
      ]);
      f.detectChanges();
      await open();
      const labels = rows().map((r) => r.querySelector('.kind')?.getAttribute('aria-label') ?? null);
      expect(labels).toEqual(['Git repo: board and git panel', 'Plain folder: agents and terminals', null]);
    });

    it('offers Add workspace on each connected remote, and says which one was picked', async () => {
      const { f, el, open, host } = await setup();
      host.remotes.set([
        { id: 'r1', name: 'Box', state: 'connected' },
        { id: 'r2', name: 'Down', state: 'offline' },
      ]);
      f.detectChanges();
      await open();
      const adds = Array.from(el.querySelectorAll<HTMLElement>('.row.add'));
      expect(adds.map((a) => a.textContent!.trim())).toEqual(['Add workspace…', 'Add workspace on Box…']);
      adds[1].click();
      expect(host.addedOn).toEqual(['r1']);
      await open();
      el.querySelector<HTMLElement>('.row.add')!.click();
      expect(host.addedOn).toEqual(['r1', null]);
    });
  });

  describe('Overview', () => {
    const key = (el: HTMLElement, k: string) =>
      el.querySelector('.search')!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    async function open() {
      const f = TestBed.createComponent(Host);
      f.detectChanges();
      const el = f.nativeElement as HTMLElement;
      el.querySelector<HTMLButtonElement>('.trigger')!.click();
      f.detectChanges();
      await f.whenStable();
      return { f, el };
    }

    it('is the first row, above the workspaces', async () => {
      const { f, el } = await open();
      const row = el.querySelector<HTMLElement>('.panel .overview')!;
      expect(row.textContent).toContain('Overview');
      expect(row.compareDocumentPosition(el.querySelector('.panel .head')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      row.click();
      f.detectChanges();
      expect(f.componentInstance.overviews).toBe(1);
      expect(el.querySelector('.panel')).toBeNull();
    });

    it('is reached with the arrow keys, before the first workspace', async () => {
      const { f, el } = await open();
      key(el, 'Home');
      key(el, 'ArrowUp');
      f.detectChanges();
      expect(el.querySelector('.overview')!.classList).toContain('active');
      key(el, 'Enter');
      expect(f.componentInstance.overviews).toBe(1);
      expect(f.componentInstance.selected).toEqual([]);
    });

    it('is left out while searching', async () => {
      const { f, el } = await open();
      const s = el.querySelector<HTMLInputElement>('.search')!;
      s.value = 'scran';
      s.dispatchEvent(new Event('input'));
      f.detectChanges();
      expect(el.querySelector('.overview')).toBeNull();
    });

    it('names the button while it is open', () => {
      const f = TestBed.createComponent(Host);
      f.componentInstance.overviewOpen.set(true);
      f.detectChanges();
      const t = (f.nativeElement as HTMLElement).querySelector('.trigger')!;
      expect(t.querySelector('.current')!.textContent).toBe('Overview');
      expect(t.getAttribute('aria-label')).toBe('Switch workspace, on Overview');
    });
  });
});
