import { TestBed } from '@angular/core/testing';
import { AgentDto, WorkspaceDto } from '../api.service';
import { ticketLookups } from '../board/ticket-tab-icon.testing';
import { WorkspaceStore } from '../workspace-store';
import { tabHost } from '../side-tab.testing';
import type { OverviewHost } from './overview.component';
import { OverviewSidebarComponent } from './overview-sidebar.component';
import { OverviewViewService } from './overview-view.service';
import { Group, SidebarModel, WorkRow } from './sidebar-model';

const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'running', kind: 'acp', ...over });
const ws = (id: string, over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents: [], groups: [], ...over });
const HMUX = ws('hmux');
const row = (id: string, over: Partial<WorkRow> = {}): WorkRow => ({
  key: `a:${id}`, ws: HMUX, agent: agent(id), sim: null, ticketTab: null, ticket: null, state: 'working', title: id, time: '3:05', under: null, split: null, section: 'chats', ...over,
});
const group = (w: WorkspaceDto, rows: WorkRow[] = []): Group => {
  const n = (s: WorkRow['state']) => rows.filter((r) => r.state === s).length;
  return { ws: w, rows: rows.map((r) => ({ ...r, ws: w })), counts: { needs: 0, quiet: n('quiet'), working: n('working'), done: n('done') } };
};
const host: OverviewHost = {
  ...tabHost, reason: () => null, tabOpen: () => false, machine: (w) => (w.connectionId ? 'studio' : null), leadName: () => null, hasTeammates: () => false,
  sims: () => [], ticketTabs: () => [], paneKey: (a) => a.id, fontSize: () => 13, theme: () => 'dark', waitingOnBg: () => false,
};

describe('OverviewSidebarComponent', () => {
  beforeEach(() => {
    localStorage.clear();
    TestBed.configureTestingModule({ providers: ticketLookups() });
  });

  function render(model: SidebarModel) {
    const f = TestBed.createComponent(OverviewSidebarComponent);
    f.componentRef.setInput('model', model);
    f.componentRef.setInput('host', host);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    document.body.appendChild(el);
    const section = (name: string) => el.querySelector<HTMLElement>(`[data-ws="${name}"]`)!;
    const fold = (name: string) => section(name).querySelector<HTMLButtonElement>('button.fold')!;
    const titles = (name: string) => [...section(name).querySelectorAll('.tab .name')].map((x) => x.textContent!.trim());
    const set = (m: SidebarModel) => (f.componentRef.setInput('model', m), f.detectChanges());
    const click = (e: HTMLElement) => (e.click(), f.detectChanges());
    const type = (t: string) => {
      const box = el.querySelector<HTMLInputElement>('.find input')!;
      box.value = t;
      box.dispatchEvent(new Event('input'));
      f.detectChanges();
    };
    return { f, el, section, fold, titles, set, click, type };
  }
  afterEach(() => document.body.querySelectorAll('hmx-overview-sidebar, [ng-version]').forEach((e) => e.remove()));

  const two = (): SidebarModel => ({ needs: [], groups: [group(HMUX, [row('Panes'), row('Find', { state: 'done', time: '' }), row('Old', { state: 'idle', time: '' })]), group(ws('blog'))] });

  it('Esc clears the search first; the next one is not its own', () => {
    const { f, el, type } = render(two());
    f.componentInstance.find();
    const box = el.querySelector<HTMLInputElement>('.find input')!;
    expect(box.placeholder).toBe('Search agents…');
    expect(document.activeElement).toBe(box);
    type('pan');
    const esc = () => box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(esc()).toBe(false);
    f.detectChanges();
    expect(box.value).toBe('');
    expect(esc()).toBe(true);
  });

  it('a click on the heading, its tile or its chevron folds it once', () => {
    const { fold, titles, click } = render(two());
    expect(fold('hmux').getAttribute('aria-expanded')).toBe('true');
    expect(titles('hmux')).toEqual(['Panes', 'Find', 'Old']);
    click(fold('hmux'));
    expect(titles('hmux')).toEqual([]);
    expect(fold('hmux').getAttribute('aria-expanded')).toBe('false');
    click(fold('hmux').querySelector<HTMLElement>('hmx-workspace-tile')!);
    expect(titles('hmux')).toEqual(['Panes', 'Find', 'Old']);
    fold('hmux').querySelector('svg')!.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(TestBed.inject(OverviewViewService).folds()).toEqual({ hmux: true });
  });

  it('× and right-click act on their row without opening it', () => {
    const { f, section, click } = render(two());
    const [opened, closed, menus] = [[], [], []] as string[][];
    f.componentInstance.open.subscribe((r) => opened.push(r.key));
    f.componentInstance.closeTab.subscribe((r) => closed.push(r.key));
    f.componentInstance.tabMenu.subscribe((x) => menus.push(x.row.key));
    click(section('hmux').querySelector<HTMLElement>('[aria-label="Remove Find"]')!);
    section('hmux').querySelector('.tab')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect([opened, closed, menus]).toEqual([[], ['a:Find'], ['a:Panes']]);
  });

  it('a reviewer has no ×, as in its workspace', () => {
    const { el } = render({ needs: [], groups: [group(HMUX, [row('R', { agent: agent('R', { reviewOf: 'x' }), under: 'x' })])] });
    expect(el.querySelector('.tab .close')).toBeNull();
  });

  it('a row is renamed in place', () => {
    const { f, el } = render(two());
    const renamed: (string | null)[] = [];
    f.componentRef.setInput('host', { ...host, renaming: (a: AgentDto) => a.id === 'Find', rename: (_: AgentDto, v: string | null) => renamed.push(v) });
    f.detectChanges();
    const box = el.querySelector<HTMLInputElement>('.tab input')!;
    expect(box.value).toBe('Find');
    expect(document.activeElement).toBe(box);
    box.value = 'Look';
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(renamed).toEqual(['Look', null]);
  });

  it('+ and “open” are beside the heading and do not fold it', () => {
    const { f, section, fold, click } = render(two());
    expect(fold('hmux').querySelector('button, hmx-new-agent-menu')).toBeNull();
    const made: unknown[] = [];
    const opened: string[] = [];
    f.componentInstance.create.subscribe((x) => made.push(x));
    f.componentInstance.openWorkspace.subscribe((x) => opened.push(x));
    click(section('hmux').querySelector<HTMLElement>('hmx-new-agent-menu .new')!);
    click([...section('hmux').querySelectorAll<HTMLElement>('hmx-agent-kind-list [role=menuitem]')].find((x) => x.textContent!.includes('Plain shell'))!);
    expect(made).toEqual([{ workspaceId: 'hmux', kind: 'shell' }]);
    click(section('hmux').querySelector<HTMLElement>('[aria-label="Open hmux"]')!);
    expect(opened).toEqual(['hmux']);
    expect(fold('hmux').getAttribute('aria-expanded')).toBe('true');
  });

  it('a folded heading still says what is in it', () => {
    const { section, fold, click } = render({ needs: [], groups: [group(HMUX, [row('Q', { state: 'quiet' }), row('Panes'), row('P2')])] });
    click(fold('hmux'));
    expect([...section('hmux').querySelectorAll('.count')].map((c) => [c.getAttribute('aria-label'), c.textContent!.trim()])).toEqual([['1 quiet', '1'], ['2 running', '2']]);
  });

  it('says which machine a workspace is on', () => {
    const { fold } = render({ needs: [], groups: [group(ws('reports', { connectionId: 'r1' }))] });
    expect(fold('reports').textContent).toContain('studio');
  });

  it('teammates wear their character; ticket and simulator tabs have their own icon', () => {
    const sim = { id: 's', udid: 'u', name: 'iPhone', kind: 'simulator' as const };
    const { f, el } = render({ needs: [], groups: [group(HMUX, [row('Lead'), row('Mate', { under: 'Lead' }), row('T-5', { agent: null, ticketTab: 5 }), row('iPhone', { agent: null, sim })])] });
    const icon = (r: Element) => r.querySelector('hmx-agent-icon, hmx-mate-icon, hmx-ticket-tab-icon, hmx-sim-icon')!.tagName.toLowerCase();
    expect([...el.querySelectorAll('.tab')].map(icon)).toEqual(['hmx-agent-icon', 'hmx-mate-icon', 'hmx-ticket-tab-icon', 'hmx-sim-icon']);
    const out: string[] = [];
    f.componentInstance.open.subscribe((r) => out.push(r.key));
    f.componentInstance.jump.subscribe((r) => out.push(`jump ${r}`));
    const last = [...el.querySelectorAll<HTMLElement>('.tab')].at(-1)!;
    last.click();
    last.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(out).toEqual(['a:iPhone']);
  });

  it('a ticket tab shows its planner’s status', () => {
    TestBed.inject(WorkspaceStore).workspaces.set([ws('hmux', { agents: [agent('P', { planOf: 'T-5' })] })]);
    const { el } = render({ needs: [], groups: [group(HMUX, [row('T-5', { agent: null, ticketTab: 5 })])] });
    expect(el.querySelector('.tab .ic-plan')).not.toBeNull();
    expect(el.querySelector('.tab .dot')!.getAttribute('data-dot')).toBe('running');
  });

  it('who needs you wears the mark its tab wears', () => {
    const { el } = render({ needs: [], groups: [group(HMUX, [row('A', { agent: agent('A', { status: 'needs_you' }) })])] });
    expect(el.querySelector('.tab[data-status=needs_you] .pill')!.textContent).toBe('!');
  });

  it('search looks into folded workspaces and leaves the folds alone', () => {
    const { el, section, fold, titles, click, type } = render(two());
    click(fold('hmux'));
    type('ol');
    expect(titles('hmux')).toEqual(['Old']);
    expect(section('blog')).toBeNull();
    click(fold('hmux'));
    type('zzz');
    expect(el.textContent).toContain('No agents match');
    type('');
    expect(titles('hmux')).toEqual([]);
    expect(TestBed.inject(OverviewViewService).folds()).toEqual({ hmux: true });
  });

  it('says so when nothing needs you, but not while searching', () => {
    const { el, type } = render(two());
    expect(el.textContent).toContain('Nothing needs you');
    type('pan');
    expect(el.textContent).not.toContain('Nothing needs you');
  });

  it('a card that comes in does not push the row under the pointer away', () => {
    const { el, set } = render(two());
    const list = el.querySelector<HTMLElement>('.list')!;
    const groups = el.querySelector<HTMLElement>('.groups')!;
    let top = 40;
    Object.defineProperty(groups, 'offsetTop', { get: () => top });
    const card = (id: string) => ({ key: `open:${id}`, ws: HMUX, agent: agent(id), ticket: null, title: id, sinceMs: 1, ask: { kind: 'open' as const, line: '?' } });
    set({ ...two() });
    top = 140;
    set({ ...two(), needs: [card('A')] });
    expect(list.scrollTop).toBe(0); // nobody points at a row
    groups.dispatchEvent(new Event('pointerenter'));
    top = 240;
    set({ ...two(), needs: [card('A'), card('B')] });
    expect(list.scrollTop).toBe(100);
    groups.dispatchEvent(new Event('pointerleave'));
    top = 40;
    set(two());
    expect(list.scrollTop).toBe(100);
  });

  it('a row’s subagents are dots before its time', () => {
    const { f, el } = render(two());
    f.componentRef.setInput('host', { ...host, elapsed: () => '3:05', burners: (x: AgentDto) => (x.id === 'Panes' ? [{ id: 's', name: 's', state: 'active' }] : []) });
    f.detectChanges();
    expect(el.querySelectorAll('hmx-burner-row').length).toBe(1);
    expect(el.querySelector('.tab hmx-burner-row + .elapsed')).toBeTruthy();
  });

  it('while the pointer or the keyboard is in it no card changes places', () => {
    const card = (id: string) => ({ key: `open:${id}`, ws: HMUX, agent: agent(id), ticket: null, title: id, sinceMs: 1, ask: { kind: 'open' as const, line: '?' } });
    const of = (...ids: string[]) => ({ needs: ids.map(card), groups: [group(HMUX, [row('A')])] });
    const { f, el, set } = render(of('A', 'B'));
    const cards = () => [...el.querySelectorAll('hmx-need-card [data-card]')].map((c) => c.getAttribute('data-card'));
    const list = el.querySelector<HTMLElement>('.list')!;
    list.dispatchEvent(new Event('pointerenter'));
    f.detectChanges();
    set(of('C', 'B', 'A'));
    expect(cards()).toEqual(['open:A', 'open:B', 'open:C']);
    list.dispatchEvent(new Event('pointerleave'));
    f.detectChanges();
    expect(cards()).toEqual(['open:C', 'open:B', 'open:A']);
    const pick = el.querySelector<HTMLElement>('[data-agent="A"]')!;
    vi.spyOn(pick, 'matches').mockReturnValue(true);
    pick.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    f.detectChanges();
    set(of('A', 'C'));
    expect(cards()).toEqual(['open:C', 'open:A']);
  });

  it('a long title is cut and does not widen it', () => {
    const { el } = render({ needs: [], groups: [group(HMUX, [row('x'.repeat(80))])] });
    const css = getComputedStyle(el.querySelector('.tab .name')!);
    expect([css.overflow, css.textOverflow, css.whiteSpace]).toEqual(['hidden', 'ellipsis', 'nowrap']);
    expect(el.scrollWidth).toBeLessThanOrEqual(el.clientWidth);
  });

  it('a click opens a row once, a double click goes to its tab', () => {
    const { f, el } = render(two());
    const out: string[] = [];
    f.componentInstance.open.subscribe((r) => out.push(`open ${r.key}`));
    f.componentInstance.jump.subscribe((id) => out.push(`jump ${id}`));
    const pick = el.querySelector<HTMLElement>('[data-agent="Panes"]')!;
    pick.dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 1 }));
    pick.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, detail: 2 }));
    expect(out).toEqual(['open a:Panes', 'jump Panes']);
  });

  it('its edge sets the width: drag, arrow keys, double click', () => {
    const { el } = render(two());
    const view = TestBed.inject(OverviewViewService);
    const edge = el.querySelector<HTMLElement>('[role=separator][aria-orientation=vertical]')!;
    const key = (k: string) => edge.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    key('ArrowRight');
    expect(view.width()).toBe(336);
    key('ArrowLeft');
    expect(view.width()).toBe(320);
    edge.dispatchEvent(new PointerEvent('pointerdown', { button: 0, clientX: 320 }));
    window.dispatchEvent(new PointerEvent('pointermove', { clientX: 400 }));
    window.dispatchEvent(new PointerEvent('pointerup'));
    window.dispatchEvent(new PointerEvent('pointermove', { clientX: 300 }));
    expect(view.width()).toBe(400);
    edge.dispatchEvent(new MouseEvent('dblclick'));
    expect(view.width()).toBe(320);
  });

  it('the window can be moved by its head, not by the search box', () => {
    const { el } = render(two());
    expect(el.querySelector('.head')!.hasAttribute('data-tauri-drag-region')).toBe(true);
    expect(el.querySelector('.find')!.closest('[data-tauri-drag-region]')).toBe(el.querySelector('.head'));
    expect(el.querySelector('.find input')!.hasAttribute('data-tauri-drag-region')).toBe(false);
  });

  describe('a linked workspace', () => {
    const far = ws('far', { connectionId: 'r1' });
    const linked = (offline = false): SidebarModel => {
      const g = group(HMUX, [row('Panes')]);
      const rows = group(far, [row('Parser')]).rows;
      return { needs: [], groups: [{ ...g, twin: { ws: far, name: 'devbox', offline, rows, counts: { needs: 0, quiet: 0, working: offline ? 0 : 1, done: 0 } } }] };
    };

    it('lists the remote’s tabs under the workspace’s own, and folds them by themselves', () => {
      const { el, titles, click } = render(linked());
      expect(titles('hmux')).toEqual(['Panes', 'Parser']);
      expect(el.querySelectorAll('.gh').length).toBe(1);
      click(el.querySelector<HTMLElement>('hmx-machine-head .head')!);
      expect(titles('hmux')).toEqual(['Panes']);
      // The same fold the workspace's sidebar uses.
      expect(TestBed.inject(OverviewViewService).folds()).toEqual({ far: true });
    });

    it('is the foot of its workspace’s box, its tabs in one list; folded, the workspace has no box', () => {
      const m = linked();
      const rows = [...m.groups[0].twin!.rows, row('Ticket', { section: 'tickets' }), row('zsh', { section: 'terminals' })];
      const { el, fold, section, click } = render({ needs: [], groups: [{ ...m.groups[0], twin: { ...m.groups[0].twin!, rows } }] });
      expect(section('hmux').classList.contains('ws-box')).toBe(true);
      expect([...el.querySelectorAll('.ws-box > .ws-foot .tab .name')].map((x) => x.textContent!.trim())).toEqual(['Parser', 'Ticket', 'zsh']);
      expect(el.querySelector('.ws-foot .sect')).toBeNull();
      click(fold('hmux'));
      expect(section('hmux').classList.contains('ws-box')).toBe(false);
      expect(el.querySelector('.ws-foot')).toBeNull();
    });

    it('stands under the heading when only the remote has tabs', () => {
      const [g] = linked().groups;
      const { el } = render({ needs: [], groups: [{ ...g, rows: [] }] });
      expect(el.querySelectorAll('.ws-box .rows').length).toBe(1);
      expect(el.querySelector('.ws-box > .ws-foot')).toBeTruthy();
    });

    it('its folded tabs show while searching', () => {
      TestBed.inject(OverviewViewService).setFold('far', true);
      const { titles, type } = render(linked());
      expect(titles('hmux')).toEqual(['Panes']);
      type('Parser');
      expect(titles('hmux')).toEqual(['Parser']);
    });

    it('the workspace’s heading counts who needs you first', () => {
      const [g] = linked().groups;
      const { section } = render({ needs: [], groups: [{ ...g, counts: { ...g.counts, needs: 1 } }] });
      expect([...section('hmux').querySelectorAll('.fold .count')].map((c) => c.getAttribute('aria-label'))).toEqual(['1 needs you', '1 running']);
    });

    it('says offline, dims its tabs and offers no new one', () => {
      const { el } = render(linked(true));
      expect(el.querySelector('hmx-machine-head .count')?.textContent).toBe('offline');
      expect(el.querySelector('.far')!.classList.contains('off')).toBe(true);
      expect(el.querySelector('hmx-machine-head hmx-new-agent-menu')).toBeNull();
    });
  });
});
