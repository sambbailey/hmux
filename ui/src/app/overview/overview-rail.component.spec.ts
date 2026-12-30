import { TestBed } from '@angular/core/testing';
import { AgentDto, WorkspaceDto } from '../api.service';
import { tabHost } from '../side-tab.testing';
import { OverviewRailComponent } from './overview-rail.component';
import { OverviewViewService } from './overview-view.service';
import { Group, NeedCard, SidebarModel, WorkRow } from './sidebar-model';

const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'running', kind: 'acp', ...over });
const ws = (id: string): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents: [], groups: [] });
const row = (id: string, state: WorkRow['state'] = 'working'): WorkRow => ({ key: `a:${id}`, ws: ws('w'), agent: agent(id), sim: null, ticketTab: null, ticket: null, state, title: id, time: '3:05', under: null, split: null, section: 'chats' });
const group = (id: string, rows: WorkRow[] = []): Group => {
  const n = (s: WorkRow['state']) => rows.filter((r) => r.state === s).length;
  return { ws: ws(id), rows, counts: { needs: 0, quiet: n('quiet'), working: n('working'), done: n('done') } };
};
const card = (id: string): NeedCard => ({ key: `open:${id}`, ws: ws('w'), agent: agent(id, { status: 'needs_you' }), ticket: null, title: `${id} title`, sinceMs: 1, ask: { kind: 'open', line: 'Which one?' } });

describe('OverviewRailComponent', () => {
  beforeEach(() => localStorage.clear());
  function render(model: SidebarModel) {
    const f = TestBed.createComponent(OverviewRailComponent);
    f.componentRef.setInput('model', model);
    f.componentRef.setInput('host', { ...tabHost, railState: () => ({ state: 'Running', stopped: false }) });
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const tile = (id: string) => el.querySelector<HTMLButtonElement>(`[data-ws="${id}"] button.tile-btn`)!;
    const label = () => [...(el.querySelector('hmx-rail-label')?.querySelectorAll('span') ?? [])].map((x) => x.textContent!.trim()).join(' ') || null;
    const mark = (id: string) => tile(id).querySelector('.hmx-mark')?.getAttribute('data-mark') ?? null;
    return { f, el, tile, label, mark };
  }

  it('who needs you comes first, then a line, then the workspaces in their order', () => {
    const { el } = render({ needs: [card('A')], groups: [group('w'), group('v')] });
    const kinds = [...el.querySelectorAll('[data-card], .line, [data-ws]')].map((e) => e.getAttribute('data-card') ?? e.getAttribute('data-ws') ?? 'line');
    expect(kinds).toEqual(['open:A', 'line', 'w', 'v']);
    expect(render({ needs: [], groups: [group('w')] }).el.querySelector('.line')).toBeNull();
  });

  it('a click on a tile folds or unfolds it, and nothing else', () => {
    const { f, el, tile } = render({ needs: [], groups: [group('w', [row('A'), row('Idle', 'idle'), { ...row('Mate'), under: 'A' }, { ...row('Review'), agent: agent('Review', { reviewOf: 'A' }), under: 'A' }])] });
    const opened: unknown[] = [];
    f.componentInstance.open.subscribe((r) => opened.push(r.key));
    expect(tile('w').getAttribute('aria-expanded')).toBe('true');
    expect([...el.querySelectorAll('.ws-box [data-agent]')].map((b) => b.getAttribute('data-agent'))).toEqual(['A', 'Idle', 'Mate']);
    expect(el.querySelector('[data-agent="Mate"]')!.closest('hmx-side-tab')!.querySelector('hmx-mate-icon')).toBeTruthy();
    tile('w').click();
    f.detectChanges();
    expect(el.querySelector('.ws-box')).toBeNull();
    expect(TestBed.inject(OverviewViewService).folds()).toEqual({ w: true });
    expect(opened).toEqual([]);
    tile('w').click();
    f.detectChanges();
    el.querySelector<HTMLElement>('[data-agent="A"]')!.click();
    expect(opened).toEqual(['a:A']);
  });

  it('a folded tile wears its most urgent state', () => {
    const view = TestBed.inject(OverviewViewService);
    for (const id of ['q', 'r', 'd', 'n']) view.setFold(id, true);
    const { mark } = render({ needs: [], groups: [group('q', [row('1', 'quiet'), row('2')]), group('r', [row('3'), row('4', 'done')]), group('d', [row('5', 'done')]), group('n'), group('o', [row('6')])] });
    expect(['q', 'r', 'd', 'n', 'o'].map(mark)).toEqual(['quiet', 'working', 'done', null, null]);
  });

  it('a linked remote is the foot of the box; its label says what it is linked to', () => {
    const g = group('hmux', [row('A')]);
    const rows = [row('B'), { ...row('T'), section: 'tickets' as const }];
    const { f, el, tile, mark, label } = render({ needs: [], groups: [{ ...g, counts: { needs: 1, quiet: 0, working: 3, done: 0 }, twin: { ws: ws('far'), name: 'devbox', offline: false, rows, counts: { needs: 1, quiet: 0, working: 2, done: 0 } } }] });
    expect([...el.querySelectorAll('.ws-box > .ws-foot [data-agent]')].map((b) => b.getAttribute('data-agent'))).toEqual(['B', 'T']);
    expect(el.querySelector('.ws-foot .line')).toBeNull();
    const head = el.querySelector<HTMLElement>('hmx-machine-head .head')!;
    head.dispatchEvent(new PointerEvent('pointerenter'));
    f.detectChanges();
    expect(label()).toBe('devbox linked to hmux · 1 needs you · 2 running');
    head.dispatchEvent(new PointerEvent('pointerleave'));
    head.click();
    f.detectChanges();
    expect(el.querySelector('.ws-foot [data-agent]')).toBeNull();
    expect(head.querySelector('.hmx-mark')?.getAttribute('data-mark')).toBe('needs_you');
    tile('hmux').click();
    f.detectChanges();
    expect(el.querySelector('.ws-foot')).toBeNull();
    expect(mark('hmux')).toBe('needs_you');
  });

  it('the label says which workspace and how many, or which agent and how it does', () => {
    const { f, el, tile, label } = render({ needs: [card('A')], groups: [group('storefront', [row('P'), row('Q'), row('R', 'done')])] });
    tile('storefront').dispatchEvent(new PointerEvent('pointerover', { bubbles: true }));
    f.detectChanges();
    expect(label()).toBe('storefront 2 running, 1 done');
    el.querySelector('[data-agent="P"]')!.dispatchEvent(new PointerEvent('pointerover', { bubbles: true }));
    f.detectChanges();
    expect(label()).toBe('P Running');
    el.dispatchEvent(new PointerEvent('pointerleave'));
    f.detectChanges();
    expect(label()).toBeNull();
    const pick = el.querySelector<HTMLElement>('[data-card]')!;
    vi.spyOn(pick, 'matches').mockReturnValue(true);
    pick.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    f.detectChanges();
    expect(label()).toBe('A title needs you');
    pick.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
    f.detectChanges();
    expect(label()).toBeNull();
  });

  it('opens again', () => {
    const view = TestBed.inject(OverviewViewService);
    view.toggleRail();
    render({ needs: [], groups: [] }).el.querySelector<HTMLElement>('[aria-label="Expand sidebar"]')!.click();
    expect(view.rail()).toBe(false);
  });
});
