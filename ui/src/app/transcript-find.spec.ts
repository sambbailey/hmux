import { TestBed } from '@angular/core/testing';
import { HmuxApi } from './api.service';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import type { CallView, Item } from './transcript-view';

/** jsdom has no Highlight API: just enough of it. */
class FakeHighlight extends Set<Range> {}
const highlights = new Map<string, FakeHighlight>();
const painted = (name: string) => [...(highlights.get(name) ?? [])].map(String);

const call = (id: string, over: Partial<CallView> = {}): CallView => ({
  id, name: 'Bash', arg: 'ls', category: 'shell', startedMs: null, result: { isError: false, summary: 'ok', text: 'ok' }, ...over,
});
const group = (...calls: CallView[]): Item => ({ type: 'group', calls, active: false });

function setup(items: Item[]) {
  const f = TestBed.createComponent(TranscriptBlocksComponent);
  f.componentRef.setInput('items', items);
  f.componentRef.setInput('running', false);
  f.detectChanges();
  const c = f.componentInstance;
  return {
    f, c, el: f.nativeElement as HTMLElement,
    find: (q: string) => { c.find(q); f.detectChanges(); },
    step: (d: 1 | -1) => { c.findStep(d); f.detectChanges(); },
    clear: () => { c.findClear(); f.detectChanges(); },
  };
}

describe('find in a transcript', () => {
  beforeEach(() => {
    highlights.clear();
    vi.stubGlobal('Highlight', FakeHighlight);
    vi.stubGlobal('CSS', { highlights });
    Range.prototype.getBoundingClientRect ??= () => new DOMRect();
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
  });
  afterEach(() => {
    TestBed.resetTestingModule(); // destroys the fixtures while the fakes are still there
    vi.unstubAllGlobals();
  });

  it('finds prompts, messages, thinking, commands, results and diffs, folded or not', () => {
    const t = setup([
      { type: 'prompt', text: 'Needle 1' },
      { type: 'text', text: 'a nee**dle** 2' },
      { type: 'thinking', text: 'needle 3' },
      group(
        call('a', { arg: 'grep needle' }),
        call('b', { result: { isError: false, summary: 'first line', text: 'first line\nNEEDLE 5' } }),
        call('c', { diff: { path: 'x', old_text: 'old needle', new_text: 'new needle' } }),
      ),
      { type: 'orphan_result', summary: 'needle 8', text: '', isError: false },
    ]);
    t.find('needle');
    expect(t.c.findState()).toEqual({ index: 7, total: 8 });
    expect(painted('hmx-find-on')).toEqual(['needle']);
    t.step(1);
    expect(t.c.findState().index).toBe(0);
    expect(painted('hmx-find-on')).toEqual(['Needle']);
    t.step(1);
    expect(painted('hmx-find-on'), 'text split by markdown').toEqual(['needle']);
  });

  it('opens what a match is in and folds it again on the way out', () => {
    const t = setup([
      { type: 'text', text: 'needle' },
      { type: 'thinking', text: 'needle' },
      group(call('a', { result: { isError: false, summary: 'x', text: 'y'.repeat(700) + ' needle' } })),
    ]);
    expect(t.el.querySelector('.call-text')).toBeNull();
    t.find('needle');
    expect(t.el.querySelector('.call-text')!.textContent, 'past the preview').toContain('needle');
    expect(painted('hmx-find-on')).toEqual(['needle']);
    t.step(-1);
    expect(t.el.querySelector('.call-text')).toBeNull();
    expect(t.el.querySelector('details')!.open).toBe(true);
    t.step(-1);
    expect(t.el.querySelector('details')!.open).toBe(false);
  });

  it('leaves the last match open when find closes, and paints nothing', () => {
    const t = setup([
      { type: 'thinking', text: 'needle' },
      group(call('a', { result: { isError: false, summary: 'x', text: 'needle' } })),
    ]);
    t.find('needle');
    t.clear();
    expect(t.el.querySelector('.call-text')).toBeTruthy();
    expect(t.el.querySelector('details')!.open).toBe(false);
    expect(painted('hmx-find-on')).toEqual([]);
    expect(t.c.findState()).toEqual({ index: -1, total: 0 });
  });

  it('counts a result line once when the text repeats it', () => {
    const t = setup([group(call('a', { result: { isError: false, summary: 'needle', text: 'needle and more' } }))]);
    t.find('needle');
    expect(t.c.findState().total).toBe(1);
  });

  it('stays on its match as the conversation grows', () => {
    const items: Item[] = [{ type: 'text', text: 'needle a' }, { type: 'text', text: 'needle b' }];
    const t = setup(items);
    t.find('needle');
    t.f.componentRef.setInput('items', [...items, { type: 'text', text: 'needle c' }]);
    t.f.detectChanges();
    expect(t.c.findState()).toEqual({ index: 1, total: 3 });
    expect(painted('hmx-find')).toHaveLength(2);
  });

  it('finds words after a mention chip', () => {
    const t = setup([{ type: 'prompt', text: 'ask [@a.ts](file:///r/a.ts), now' }]);
    t.find('now');
    expect(painted('hmx-find-on')).toEqual(['now']);
  });

  it("leaves another pane's highlights alone", () => {
    const a = setup([{ type: 'text', text: 'needle' }]);
    const b = setup([{ type: 'text', text: 'needle' }]);
    a.find('needle');
    b.find('needle');
    expect(painted('hmx-find-on')).toHaveLength(2);
    b.f.destroy();
    expect(painted('hmx-find-on')).toHaveLength(1);
  });

  it('no match, and an empty field', () => {
    const t = setup([{ type: 'text', text: 'hello' }]);
    t.find('zzz');
    expect(t.c.findState()).toEqual({ index: -1, total: 0 });
    t.step(-1);
    t.find('');
    expect(t.c.findState()).toEqual({ index: -1, total: 0 });
  });

  it('without the Highlight API marks the block', () => {
    vi.unstubAllGlobals();
    const t = setup([{ type: 'text', text: 'needle' }]);
    t.find('needle');
    expect(t.el.querySelector('.hmx-find-block')).toBeTruthy();
    t.clear();
    expect(t.el.querySelector('.hmx-find-block')).toBeNull();
  });
});
