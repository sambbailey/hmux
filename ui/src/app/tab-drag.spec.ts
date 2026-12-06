import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { DragTarget, TabDrag } from './tab-drag';

function down(x = 0, y = 0): PointerEvent {
  return { clientX: x, clientY: y, pointerId: 1, button: 0, currentTarget: document.createElement('div') } as unknown as PointerEvent;
}
function move(x: number, y: number): void {
  window.dispatchEvent(new MouseEvent('pointermove', { clientX: x, clientY: y }));
}
function up(x: number, y: number): void {
  window.dispatchEvent(new MouseEvent('pointerup', { clientX: x, clientY: y }));
}

function el(attrs: Record<string, string>, rect?: Partial<DOMRect>): HTMLElement {
  const e = document.createElement('div');
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (rect) e.getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 100, ...rect }) as DOMRect;
  document.body.appendChild(e);
  return e;
}

describe('TabDrag', () => {
  let drag: TabDrag;
  let drops: DragTarget[];
  beforeEach(() => {
    drag = TestBed.inject(TabDrag);
    drops = [];
    drag.onDrop = (_id, t) => drops.push(t);
    (document as any).elementsFromPoint = vi.fn(() => []);
  });
  afterEach(() => {
    document.body.innerHTML = '';
    drag.cancel();
  });

  it('starts only after 6px of movement', () => {
    drag.start('a', down(10, 10));
    expect(drag.state()).toBeNull();
    move(13, 12);
    expect(drag.state()).toBeNull();
    move(17, 10);
    expect(drag.state()).toEqual({ agentId: 'a', x: 17, y: 10 });
  });

  it('a release before the threshold is not a drop', () => {
    drag.start('a', down(10, 10));
    move(12, 10);
    up(12, 10);
    expect(drops).toEqual([]);
  });

  it('hit resolves cell with its zone, tab, strip and none', () => {
    const cell = el({ 'data-cell': 'c1' }, { left: 0, top: 0, width: 100, height: 100 });
    const tab = el({ 'data-tab': 't1' });
    const strip = el({ 'data-strip': '' });
    const stub = document.elementsFromPoint as ReturnType<typeof vi.fn>;
    stub.mockReturnValue([cell]);
    expect(drag.hit(5, 50)).toEqual({ kind: 'cell', agentId: 'c1', zone: 'left' });
    expect(drag.hit(50, 50)).toEqual({ kind: 'cell', agentId: 'c1', zone: 'center' });
    stub.mockReturnValue([tab, strip]);
    expect(drag.hit(1, 1)).toEqual({ kind: 'tab', agentId: 't1' });
    stub.mockReturnValue([strip]);
    expect(drag.hit(1, 1)).toEqual({ kind: 'strip' });
    stub.mockReturnValue([document.body]);
    expect(drag.hit(1, 1)).toEqual({ kind: 'none' });
  });

  it('finds an ancestor marker for a child element', () => {
    const tab = el({ 'data-tab': 't9' });
    const kid = document.createElement('span');
    tab.appendChild(kid);
    (document.elementsFromPoint as ReturnType<typeof vi.fn>).mockReturnValue([kid]);
    expect(drag.hit(0, 0)).toEqual({ kind: 'tab', agentId: 't9' });
  });

  it('drop reports the final target and clears state', () => {
    const strip = el({ 'data-strip': '' });
    (document.elementsFromPoint as ReturnType<typeof vi.fn>).mockReturnValue([strip]);
    drag.start('a', down(0, 0));
    move(20, 0);
    up(20, 0);
    expect(drops).toEqual([{ kind: 'strip' }]);
    expect(drag.state()).toBeNull();
  });

  it('Escape cancels without a drop', () => {
    drag.start('a', down(0, 0));
    move(20, 0);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(drag.state()).toBeNull();
    up(20, 0);
    expect(drops).toEqual([]);
  });

  it('Escape during a drag does not reach other keydown handlers; with no drag it does', () => {
    const seen = vi.fn();
    document.body.addEventListener('keydown', seen);
    drag.start('a', down(0, 0));
    move(20, 0);
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(seen).not.toHaveBeenCalled();
    expect(drag.state()).toBeNull();
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(seen).toHaveBeenCalledTimes(1);
    document.body.removeEventListener('keydown', seen);
    up(20, 0);
  });

  it('after Escape cancels, releasing on a tab does not click-select, and nothing leaks', async () => {
    const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
    {
      const live = new Set<string>();
      const key = (t: string, l: unknown) => `${t}:${String(l)}`;
      const ids = new Map<unknown, number>();
      const id = (l: unknown) => (ids.has(l) ? ids.get(l)! : (ids.set(l, ids.size), ids.size - 1));
      const origAdd = window.addEventListener.bind(window);
      const origRemove = window.removeEventListener.bind(window);
      const add = vi.spyOn(window, 'addEventListener').mockImplementation((t: any, l: any, o?: any) => {
        live.add(key(t, id(l)));
        origAdd(t, l, o);
      });
      const remove = vi.spyOn(window, 'removeEventListener').mockImplementation((t: any, l: any, o?: any) => {
        live.delete(key(t, id(l)));
        origRemove(t, l, o);
      });
      const btn = document.createElement('button');
      document.body.appendChild(btn);
      const onClick = vi.fn();
      btn.addEventListener('click', onClick);
      drag.start('a', down(0, 0));
      move(20, 0);
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      // the button is still held; a late timer must not drop the eater
      await sleep(30);
      up(20, 0);
      btn.click();
      expect(onClick).not.toHaveBeenCalled();
      await sleep(30);
      btn.click();
      expect(onClick).toHaveBeenCalledTimes(1);
      expect([...live]).toEqual([]);
      add.mockRestore();
      remove.mockRestore();
    }
  });

  it.each([
    ['window blur', () => window.dispatchEvent(new Event('blur'))],
    ['a new pointerdown', () => window.dispatchEvent(new MouseEvent('pointerdown'))],
  ])('after Escape, %s disarms the click eater without a pointerup', (_n, trigger) => {
    const btn = document.createElement('button');
    document.body.appendChild(btn);
    const onClick = vi.fn();
    btn.addEventListener('click', onClick);
    drag.start('a', down(0, 0));
    move(20, 0);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    trigger();
    btn.click();
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it('swallows the click that follows a drag', () => {
    const btn = document.createElement('button');
    document.body.appendChild(btn);
    const onClick = vi.fn();
    btn.addEventListener('click', onClick);
    drag.start('a', down(0, 0));
    move(20, 0);
    up(20, 0);
    btn.click();
    expect(onClick).not.toHaveBeenCalled();
  });
});
