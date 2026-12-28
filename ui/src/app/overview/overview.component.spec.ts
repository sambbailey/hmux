import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, WorkspaceDto } from '../api.service';
import type { Burner } from '../burners';
import { BurnerPopup } from '../burner-popup';
import { OverviewComponent, OverviewHost } from './overview.component';
import { ServerCalls } from './server-calls.service';

const NOW = 10_000_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', statusChangedMs: NOW - 60_000, ...over });
const ws = (id: string, agents: AgentDto[], over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents, groups: [], ...over });

const LIST = [
  ws('hmux', [agent('Tickets', { status: 'needs_you' }), agent('Panes', { status: 'running' })]),
  ws('store', [agent('Cart', { status: 'done' })], { connectionId: 'r1' }),
  ws('empty', []),
];

describe('OverviewComponent', () => {
  const stop = vi.fn();
  const watchActions = vi.fn(() => stop);
  beforeEach(() => {
    stop.mockClear();
    watchActions.mockClear();
    TestBed.configureTestingModule({
      providers: [{ provide: ServerCalls, useValue: { lastActions: signal(new Map([['Panes', 'Edit pane.rs']])), watchActions } }],
    });
  });

  function render(list = LIST, over: Partial<OverviewHost> = {}) {
    const f = TestBed.createComponent(OverviewComponent);
    const host: OverviewHost = {
      elapsed: () => '3:05', reason: () => 'Needs permission: Bash', tabOpen: () => false, burners: () => [], finished: () => 0,
      machine: (w) => (w.connectionId ? 'build-box' : null), leadName: () => null, hasTeammates: () => false, ...over,
    };
    f.componentRef.setInput('workspaces', list);
    f.componentRef.setInput('now', NOW);
    f.componentRef.setInput('host', host);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const box = (name: string) => el.querySelector<HTMLElement>(`section[aria-label="${name}"]`)!;
    const rows = (name: string) => [...box(name).querySelectorAll('.nm')].map((x) => x.textContent!.trim());
    const show = (label: string) => {
      [...el.querySelectorAll<HTMLElement>('.hmx-seg button')].find((b) => b.textContent!.includes(label))!.click();
      f.detectChanges();
    };
    return { f, el, box, rows, show };
  }

  it('draws a box per workspace, with its machine when it is not this Mac', () => {
    const { el, box, rows } = render();
    expect(el.querySelectorAll('section').length).toBe(3);
    expect(rows('hmux')).toEqual(['Tickets', 'Panes']);
    expect(box('store').querySelector('.mach')!.textContent).toBe('build-box');
    expect(box('hmux').querySelector('.mach')).toBeNull();
    expect(box('hmux').textContent).toContain('Edit pane.rs');
    expect(box('hmux').textContent).toContain('Needs permission: Bash');
  });

  it('a filter leaves the boxes where they are', () => {
    const { el, box, rows, show } = render();
    const order = () => [...el.querySelectorAll('.col')].map((c) => [...c.querySelectorAll('section')].map((s) => s.getAttribute('aria-label')));
    const before = order();
    show('Need you');
    expect(order()).toEqual(before);
    expect(rows('hmux')).toEqual(['Tickets']);
    expect(box('store').textContent).toContain('None here');
    expect(box('empty').textContent).toContain('None here');
    show('All');
    expect(box('empty').textContent).not.toContain('None here');
  });

  it('shows how many each filter has', () => {
    const { el } = render();
    const seg = [...el.querySelectorAll('.hmx-seg button')].map((b) => b.textContent!.replace(/\s+/g, ' ').trim());
    expect(seg).toEqual(['All 3', 'Need you 1', 'Quiet 0', 'Working 1', 'Done 1']);
  });

  it('opens a workspace, an agent, and a new tab in the right place', () => {
    const { f, el, box } = render();
    const opened: string[] = [];
    f.componentInstance.openWorkspace.subscribe((id) => opened.push(`ws ${id}`));
    f.componentInstance.openAgent.subscribe((id) => opened.push(`agent ${id}`));
    f.componentInstance.create.subscribe((e) => opened.push(`${e.kind} in ${e.workspaceId}`));
    box('store').querySelector<HTMLElement>('.ws')!.click();
    box('hmux').querySelector<HTMLElement>('.row .pick')!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    box('store').querySelector<HTMLElement>('hmx-new-agent-menu .new')!.click();
    f.detectChanges();
    [...el.querySelectorAll<HTMLElement>('hmx-agent-kind-list button, hmx-agent-kind-list [role=menuitem]')].find((b) => b.textContent!.includes('Terminal'))!.click();
    expect(opened).toEqual(['ws store', 'agent Tickets', 'shell in store']);
  });

  it('a lead’s dots open the list of its subagents, finished ones too', () => {
    const b: Burner[] = [{ id: 's', name: 'tests', state: 'active' }];
    const { box } = render(LIST, { burners: (a) => (a.id === 'Panes' ? b : []), finished: (a) => (a.id === 'Cart' ? 2 : 0) });
    expect(box('hmux').querySelectorAll('hmx-burner-row button').length).toBe(1);
    expect(box('store').querySelector('hmx-burner-row')!.textContent).toContain('2');
    box('hmux').querySelector<HTMLElement>('hmx-burner-row button')!.click();
    expect(TestBed.inject(BurnerPopup).shown()?.leadId).toBe('Panes');
    TestBed.inject(BurnerPopup).hide();
  });

  it('an 80-character name does not widen the box', () => {
    const name = 'n'.repeat(80);
    const { f, box } = render([ws('w', [agent(name)], { name: 'w'.repeat(40) })]);
    document.body.appendChild(f.nativeElement);
    const nm = box('w'.repeat(40)).querySelector('.nm')!;
    expect(getComputedStyle(nm).textOverflow).toBe('ellipsis');
    expect(getComputedStyle(nm).overflow).toBe('hidden');
    expect(getComputedStyle(box('w'.repeat(40)).parentElement!).minWidth).toMatch(/^0(px)?$/);
  });

  it('asks what agents did last only while it is on screen', () => {
    const { f } = render();
    expect(watchActions).toHaveBeenCalledOnce();
    expect(stop).not.toHaveBeenCalled();
    f.destroy();
    expect(stop).toHaveBeenCalledOnce();
  });
});
