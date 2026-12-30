/** The message box's text field, for specs: what a textarea's `value` and `input` were. */
import { redo, undo } from '@codemirror/commands';
import { EditorView } from '@codemirror/view';

export function boxField(root: ParentNode) {
  // jsdom lays nothing out, and CodeMirror measures.
  Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
  const view = () => EditorView.findFromDOM(root.querySelector<HTMLElement>('.field .cm-editor')!)!;
  return {
    get el() {
      return view().contentDOM;
    },
    get value() {
      return view().state.doc.toString();
    },
    get caret() {
      return view().state.selection.main.head;
    },
    get placeholder() {
      return view().contentDOM.getAttribute('aria-placeholder');
    },
    /** Replaces everything, as the owner's typing, with the caret at the end. */
    type(text: string) {
      view().dispatch({ changes: { from: 0, to: view().state.doc.length, insert: text }, selection: { anchor: text.length }, userEvent: 'input.type' });
    },
    select(from: number, to = from) {
      view().dispatch({ selection: { anchor: from, head: to } });
    },
    undo: () => undo(view()),
    redo: () => redo(view()),
  };
}

/** The names of the chips in the text. */
export const chips = (root: ParentNode): string[] => [...root.querySelectorAll('.field hmx-mention .n')].map((c) => c.textContent!);
