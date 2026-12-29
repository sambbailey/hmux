import { TestBed } from '@angular/core/testing';
import { Component, input, output } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, GroupDto, HmuxApi, LayoutNode } from './api.service';
import { AgentCellComponent } from './agent-cell.component';
import { GroupViewComponent } from './group-view.component';

@Component({ selector: 'hmx-agent-cell', template: '<ng-content />' })
class StubCell {
  agent = input.required<AgentDto>();
  focused = input(false);
  active = input(true);
  paneKey = input('');
  leadName = input<string | null>(null);
  hasTeammates = input(false);
  fontSize = input(13);
  theme = input('dark');
  elapsed = input<string | null>(null);
  waitingOnBg = input(false);
  openSub = input<unknown>(null);
  peek = input(false);
  login = output<void>();
  runAgain = output<void>();
  focusCell = output<void>();
  closeSub = output<void>();
  messageLead = output<unknown>();
}

const leaf = (agentId: string): LayoutNode => ({ type: 'leaf', agentId });
const ag = (id: string): AgentDto => ({ id, name: id, status: 'idle', kind: 'shell' }) as AgentDto;
const tree4: LayoutNode = {
  type: 'split',
  dir: 'row',
  ratio: 0.5,
  a: { type: 'split', dir: 'col', ratio: 0.5, a: leaf('a1'), b: leaf('a2') },
  b: { type: 'split', dir: 'col', ratio: 0.5, a: leaf('a3'), b: leaf('a4') },
};

function render(tree: LayoutNode, focusedId = 'a1', ids = ['a1', 'a2', 'a3', 'a4']) {
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
  TestBed.overrideComponent(GroupViewComponent, { remove: { imports: [AgentCellComponent] }, add: { imports: [StubCell] } });
  const f = TestBed.createComponent(GroupViewComponent);
  const group: GroupDto = { id: 'g1', tree };
  f.componentRef.setInput('group', group);
  f.componentRef.setInput('focusedId', focusedId);
  f.componentRef.setInput('agents', ids.map(ag));
  f.componentRef.setInput('paneKey', (id: string) => `${id}:0`);
  f.detectChanges();
  return f;
}

describe('GroupViewComponent', () => {
  it('renders one cell per leaf with the right nesting and data-cell attributes', () => {
    const el = render(tree4).nativeElement as HTMLElement;
    const cells = Array.from(el.querySelectorAll('[data-cell]')).map((c) => c.getAttribute('data-cell'));
    expect(cells).toEqual(['a1', 'a2', 'a3', 'a4']);
    const root = el.querySelector('.split') as HTMLElement;
    expect(root.dataset['dir']).toBe('row');
    const kids = Array.from(root.querySelectorAll(':scope > .slot > .split'));
    expect(kids.length).toBe(2);
    expect((kids[0] as HTMLElement).dataset['dir']).toBe('col');
    expect(kids[0].querySelectorAll('[data-cell]').length).toBe(2);
    expect(el.querySelectorAll('.divider').length).toBe(3);
  });

  it('only the focused cell is active', () => {
    const f = render(tree4, 'a3');
    const cells = f.debugElement.queryAll((d) => d.name === 'hmx-agent-cell').map((d) => d.componentInstance as StubCell);
    expect(cells.map((c) => c.agent().id)).toEqual(['a1', 'a2', 'a3', 'a4']);
    expect(cells.map((c) => c.active())).toEqual([false, false, true, false]);
    expect(cells.map((c) => c.focused())).toEqual([false, false, true, false]);
  });

  it('a cell reporting focus emits focusCell with its agent id', () => {
    const f = render(tree4);
    const spy = vi.fn();
    f.componentInstance.focusCell.subscribe(spy);
    const cells = f.debugElement.queryAll((d) => d.name === 'hmx-agent-cell');
    (cells[2].componentInstance as StubCell).focusCell.emit();
    expect(spy).toHaveBeenCalledWith('a3');
  });

  it('a stale leaf (agent gone) is skipped and does not crash', () => {
    const el = render(tree4, 'a1', ['a1', 'a2', 'a4']).nativeElement as HTMLElement;
    expect(Array.from(el.querySelectorAll('[data-cell]')).map((c) => c.getAttribute('data-cell'))).toEqual(['a1', 'a2', 'a4']);
  });

  it('only the focused cell shows the workspace path', () => {
    const f = render(tree4, 'a2');
    f.componentRef.setInput('pathText', '~/x');
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelectorAll('.ws-path').length).toBe(1);
    expect(el.querySelector('[data-cell="a2"] .ws-path')).toBeTruthy();
  });

  function drag(f: ReturnType<typeof render>, from: number, to: number, size = 1000) {
    const el = f.nativeElement as HTMLElement;
    const div = (el.querySelector('.split') as HTMLElement).querySelector(':scope > .divider') as HTMLElement;
    const box = div.parentElement!;
    box.getBoundingClientRect = () => ({ left: 0, top: 0, width: size, height: size, right: size, bottom: size, x: 0, y: 0, toJSON() {} }) as DOMRect;
    const spy = vi.fn();
    f.componentInstance.ratioChange.subscribe(spy);
    const ev = (type: string, x: number) => new MouseEvent(type, { clientX: x, clientY: x, bubbles: true });
    div.dispatchEvent(ev('pointerdown', from));
    window.dispatchEvent(ev('pointermove', to));
    expect(spy).not.toHaveBeenCalled(); // not per move
    window.dispatchEvent(ev('pointerup', to));
    return spy;
  }

  it('divider drag emits ratioChange once on pointer-up with the root path', () => {
    const spy = drag(render(tree4), 500, 300);
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy).toHaveBeenCalledWith({ path: [], ratio: 0.3 });
  });

  it('divider drag clamps to the 160px minimum cell', () => {
    const spy = drag(render(tree4), 500, 20);
    expect(spy).toHaveBeenCalledWith({ path: [], ratio: 0.16 });
  });

  it('divider drag clamps the far side to the 160px minimum too', () => {
    const spy = drag(render(tree4), 500, 990);
    expect(spy).toHaveBeenCalledWith({ path: [], ratio: 0.84 });
  });

  it('nested divider reports its path', () => {
    const f = render(tree4);
    const el = f.nativeElement as HTMLElement;
    const div = el.querySelectorAll('.divider')[0] as HTMLElement; // first in DOM: inside the first child (col split)
    div.parentElement!.getBoundingClientRect = () => ({ left: 0, top: 0, width: 500, height: 1000, right: 500, bottom: 1000, x: 0, y: 0, toJSON() {} }) as DOMRect;
    const spy = vi.fn();
    f.componentInstance.ratioChange.subscribe(spy);
    div.dispatchEvent(new MouseEvent('pointerdown', { clientX: 0, clientY: 500, bubbles: true }));
    window.dispatchEvent(new MouseEvent('pointerup', { clientX: 0, clientY: 600, bubbles: true }));
    expect(spy).toHaveBeenCalledWith({ path: ['a'], ratio: 0.6 });
  });
});
