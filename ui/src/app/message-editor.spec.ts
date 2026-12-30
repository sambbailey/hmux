import { redo, undo } from '@codemirror/commands';
import { EditorView, runScopeHandlers } from '@codemirror/view';
import { vi } from 'vitest';
import { createMessageEditor, type EditorHooks, type MessageEditor } from './message-editor';
import { mentionLink } from './mentions';

const a = mentionLink('/r/a.ts');
const b = mentionLink('/r/b.ts');

describe('message editor', () => {
  beforeAll(() => void (Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList));
  let editor: MessageEditor;
  afterEach(() => {
    editor.destroy();
    document.body.replaceChildren();
  });

  const chips = new Map<HTMLElement, { name: string; selected: boolean; remove: () => void }>();
  const hooks: EditorHooks = {
    mount(host, _ref, name, selected, remove) {
      const chip = { name, selected, remove };
      chips.set(host, chip);
      host.textContent = name;
      return { update: (n, s) => Object.assign(chip, { name: n, selected: s }), destroy: () => chips.delete(host) };
    },
    change: vi.fn(),
    caret: vi.fn(),
    keydown: () => false,
    paste: () => false,
  };
  const make = (text: string, caret = text.length) => (editor = createMessageEditor(document.body, text, caret, hooks));
  const text = () => editor.view.state.doc.toString();
  const sel = () => [editor.view.state.selection.main.anchor, editor.view.state.selection.main.head];
  const key = (k: string) => runScopeHandlers(editor.view, new KeyboardEvent('keydown', { key: k }), 'editor');
  const select = (anchor: number, head = anchor) => editor.view.dispatch({ selection: { anchor, head } });
  /** As typing does: through the input handlers first. */
  const type = (ch: string) => {
    const { from, to } = editor.view.state.selection.main;
    const insert = () => editor.view.state.update({ changes: { from, to, insert: ch }, selection: { anchor: from + ch.length } });
    if (!editor.view.state.facet(EditorView.inputHandler).some((h) => h(editor.view, from, to, ch, insert))) editor.view.dispatch(insert());
  };
  const clip = (type: 'copy' | 'cut' | 'paste', value = '') => {
    const data = new Map<string, string>([['text/plain', value]]);
    const e = new Event(type, { bubbles: true, cancelable: true });
    Object.defineProperty(e, 'clipboardData', {
      value: { getData: (t: string) => data.get(t) ?? '', setData: (t: string, v: string) => data.set(t, v), clearData: () => data.clear(), items: [] },
    });
    editor.view.contentDOM.dispatchEvent(e);
    return data.get('text/plain') ?? '';
  };

  it('draws each link as a chip', () => {
    make(`see ${a} and ${b}, ok`);
    expect([...chips.values()].map((c) => c.name)).toEqual(['a.ts', 'b.ts']);
    expect(document.querySelector('.hmx-mention-run')?.textContent).toBe('b.ts,');
  });

  it('Backspace and Delete take a chip whole', () => {
    make(`x${a}${b}y`, 1 + a.length);
    key('Backspace');
    expect(text()).toBe(`x${b}y`);
    key('Delete');
    expect(text()).toBe('xy');
  });

  it('an arrow selects the chip, the same again passes it', () => {
    make(`x${a}y`, 1);
    key('ArrowRight');
    expect(sel()).toEqual([1, 1 + a.length]);
    expect([...chips.values()][0].selected).toBe(true);
    key('ArrowRight');
    expect(sel()).toEqual([1 + a.length, 1 + a.length]);
    key('ArrowLeft');
    expect(sel()).toEqual([1 + a.length, 1]);
    key('ArrowLeft');
    expect(sel()).toEqual([1, 1]);
  });

  it('undo brings a removed chip back, redo takes it again', () => {
    make(`x ${a} y`, 2 + a.length);
    key('Backspace');
    expect(text()).toBe('x  y');
    undo(editor.view);
    expect(text()).toBe(`x ${a} y`);
    redo(editor.view);
    expect(text()).toBe('x  y');
  });

  it('× removes it, with one of the two spaces around it', () => {
    make(`x ${a} y`);
    [...chips.values()][0].remove();
    expect(text()).toBe('x y');
    expect(hooks.change).toHaveBeenLastCalledWith('x y', expect.any(Number), true);
  });

  it('pick adds a space unless one follows', () => {
    make('see @a now');
    editor.pick(4, 6, '/r/a.ts');
    expect(text()).toBe(`see ${a} now`);
    expect(sel()[1]).toBe(5 + a.length);
  });

  it('a pick is one undo step of its own', () => {
    make('see @a');
    editor.pick(4, 6, '/r/a.ts');
    key('Backspace');
    key('Backspace');
    undo(editor.view);
    expect(text()).toBe(`see ${a} `);
  });

  it('punctuation typed right after a pick takes the added space', () => {
    make('see @a');
    editor.pick(4, 6, '/r/a.ts');
    expect(text()).toBe(`see ${a} `);
    type(',');
    expect(text()).toBe(`see ${a},`);
    type(' ');
    expect(text()).toBe(`see ${a}, `);
  });

  it('a letter keeps the space, and so does punctuation typed later', () => {
    make('@a');
    editor.pick(0, 2, '/r/a.ts');
    type('a');
    type('.');
    expect(text()).toBe(`${a} a.`);
  });

  it('copy gives @names, and pasting that back gives the chips', () => {
    make(`x ${a} y`);
    editor.view.focus();
    select(0, text().length);
    expect(clip('copy')).toBe('x @a.ts y');
    select(text().length);
    clip('paste', 'x @a.ts y');
    expect(text()).toBe(`x ${a} yx ${a} y`);
    clip('paste', ' @a.ts');
    expect(text().endsWith(' @a.ts')).toBe(true);
  });

  it('copy and cut with nothing selected do nothing', () => {
    make(`x ${a}`);
    editor.view.focus();
    clip('cut');
    expect(text()).toBe(`x ${a}`);
  });

  it('an outside edit can be undone, a reset cannot', () => {
    make('one');
    editor.edit('one two', 7);
    expect(hooks.change).toHaveBeenLastCalledWith('one two', 7, false);
    undo(editor.view);
    expect(text()).toBe('one');
    editor.reset('other', 2);
    expect(sel()).toEqual([2, 2]);
    expect(undo(editor.view)).toBe(false);
    expect(text()).toBe('other');
  });

  it('edits of one dictation are one undo step', () => {
    make('fix ');
    editor.edit('fix please', 10, 1);
    select(0);
    editor.edit('fix please fix teh', 18, 1);
    editor.edit('fix please fix the test', 23, 1);
    undo(editor.view);
    expect(text()).toBe('fix ');
    redo(editor.view);
    expect(text()).toBe('fix please fix the test');
  });

  it('typing right after a dictation is its own undo step', () => {
    make('');
    editor.edit('hello', 5, 1);
    type('!');
    undo(editor.view);
    expect(text()).toBe('hello');
    undo(editor.view);
    expect(text()).toBe('');
  });

  it('another dictation, or an edit in between, starts a new undo step', () => {
    make('');
    editor.edit('one', 3, 1);
    editor.edit('one two', 7, 2);
    undo(editor.view);
    expect(text()).toBe('one');
    editor.reset('', 0);
    editor.edit('one', 3, 1);
    editor.edit('one\n\nback', 9);
    editor.edit('one more\n\nback', 8, 1);
    undo(editor.view);
    expect(text()).toBe('one\n\nback');
    undo(editor.view);
    expect(text()).toBe('one');
  });

  it('keeps attributes and placeholder across a reset', () => {
    make('');
    editor.attributes({ 'aria-label': 'Say', 'aria-controls': null });
    editor.placeholder('Type here');
    editor.reset('', 0);
    expect(editor.view.contentDOM.getAttribute('aria-label')).toBe('Say');
    expect(document.querySelector('.cm-placeholder')?.textContent).toBe('Type here');
  });
});
