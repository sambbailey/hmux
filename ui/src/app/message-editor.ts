/**
 * The message box's text field: CodeMirror over the draft string, with its
 * mention links drawn as chips. Offsets are the draft's own. No Angular; only
 * ever loaded with `import()`, as the startup bundle is at its size limit.
 */
import { history, historyKeymap, isolateHistory, standardKeymap } from '@codemirror/commands';
import { Annotation, Compartment, EditorState, Prec, StateEffect, StateField, Transaction, type Extension } from '@codemirror/state';
import { Decoration, EditorView, WidgetType, keymap, placeholder as placeholderText, type DecorationSet } from '@codemirror/view';
import { chipNames } from './at-mention';
import { TAIL, mentionLink, mentionsIn, plainMentions, type Mention } from './mentions';

export interface MentionView {
  update(name: string, selected: boolean): void;
  destroy(): void;
}

export interface EditorHooks {
  mount(host: HTMLElement, ref: string, name: string, selected: boolean, remove: () => void): MentionView;
  change(text: string, caret: number, byUser: boolean): void;
  caret(at: number): void;
  keydown(e: KeyboardEvent): boolean;
  paste(e: ClipboardEvent): boolean;
}

export interface MessageEditor {
  readonly view: EditorView;
  /** Another text altogether, with nothing to undo back to. */
  reset(text: string, caret: number): void;
  /** A change from outside the field, which ⌘Z takes back. Edits in a row with the same `dictation` are one ⌘Z. */
  edit(text: string, caret: number, dictation?: number): void;
  /** A picked mention in place of `from`..`to`. */
  pick(from: number, to: number, ref: string): void;
  attributes(a: Record<string, string | null>): void;
  placeholder(text: string): void;
  destroy(): void;
}

/** Not typed by the owner. */
const quiet = Annotation.define<boolean>();
/** The dictation an edit came from. */
const dictated = Annotation.define<number>();
/** A pick added a space here. */
const addedSpace = StateEffect.define<number>();
/** Punctuation that takes the added space's place. */
const CLOSING = /^[.,;:!?)]$/;

/** The space the last pick added, until the next edit or caret move. */
const added = StateField.define<number | null>({
  create: () => null,
  update(at, tr) {
    for (const e of tr.effects) if (e.is(addedSpace)) return e.value;
    return tr.docChanged || (tr.selection && !tr.selection.eq(tr.startState.selection)) ? null : at;
  },
});

/** What the last copy gave other apps, and what was copied: pasted back, the chips return. */
let copied: { plain: string; raw: string } | null = null;

export function createMessageEditor(parent: HTMLElement, text: string, caret: number, hooks: EditorHooks): MessageEditor {
  const mounted = new WeakMap<HTMLElement, MentionView>();

  class Chip extends WidgetType {
    constructor(
      readonly ref: string,
      readonly name: string,
      readonly selected: boolean,
    ) {
      super();
    }
    override eq(o: Chip): boolean {
      return o.ref === this.ref && o.name === this.name && o.selected === this.selected;
    }
    toDOM(view: EditorView): HTMLElement {
      const host = document.createElement('hmx-mention');
      host.dataset['ref'] = this.ref;
      mounted.set(host, hooks.mount(host, this.ref, this.name, this.selected, () => remove(view, host)));
      host.addEventListener('mousedown', (e) => {
        // The × leaves the caret where it is.
        e.preventDefault();
        if ((e.target as Element).closest('button')) return;
        const m = at(view, host);
        if (!m) return;
        view.dispatch({ selection: { anchor: m.start, head: m.end } });
        view.focus();
      });
      return host;
    }
    /** The same mention keeps its chip, so its icon doesn't flicker. */
    override updateDOM(dom: HTMLElement): boolean {
      if (dom.dataset['ref'] !== this.ref) return false;
      mounted.get(dom)!.update(this.name, this.selected);
      return true;
    }
    override destroy(dom: HTMLElement): void {
      mounted.get(dom)?.destroy();
    }
  }

  const at = (view: EditorView, host: HTMLElement): Mention | undefined => {
    const pos = view.posAtDOM(host);
    return mentionsIn(view.state.doc.toString()).find((m) => m.start === pos);
  };

  function remove(view: EditorView, host: HTMLElement): void {
    const m = at(view, host);
    if (!m) return;
    // One of two spaces left around it goes too.
    const both = view.state.sliceDoc(m.start - 1, m.start) === ' ' && view.state.sliceDoc(m.end, m.end + 1) === ' ';
    view.dispatch({ changes: { from: m.start, to: m.end + (both ? 1 : 0) }, userEvent: 'delete', annotations: isolateHistory.of('full') });
  }

  function draw(state: EditorState): { all: DecorationSet; chips: DecorationSet } {
    const doc = state.doc.toString();
    const mentions = mentionsIn(doc);
    const names = chipNames([...new Set(mentions.map((m) => m.ref))]);
    const chips = mentions.map((m) => {
      const selected = state.selection.ranges.some((r) => !r.empty && r.from <= m.start && r.to >= m.end);
      return Decoration.replace({ widget: new Chip(m.ref, names[m.ref], selected) }).range(m.start, m.end);
    });
    // A chip and the punctuation after it stay on one line.
    const runs = mentions.flatMap((m) => {
      const tail = TAIL.exec(doc.slice(m.end))![0].length;
      return tail ? [Decoration.mark({ class: 'hmx-mention-run', inclusive: true }).range(m.start, m.end + tail)] : [];
    });
    return { all: Decoration.set([...chips, ...runs], true), chips: Decoration.set(chips) };
  }

  const drawn = StateField.define<{ all: DecorationSet; chips: DecorationSet }>({
    create: draw,
    update: (value, tr) => (tr.docChanged || tr.selection ? draw(tr.state) : value),
    provide: (field) => [
      EditorView.decorations.from(field, (v) => v.all),
      EditorView.atomicRanges.of((view) => view.state.field(field).chips),
    ],
  });

  /** ← or → beside a chip selects it; from there the standard movement passes it. */
  const selectChip = (forward: boolean) => (view: EditorView): boolean => {
    const { main } = view.state.selection;
    if (!main.empty) return false;
    const m = mentionsIn(view.state.doc.toString()).find((x) => (forward ? x.start : x.end) === main.head);
    if (!m) return false;
    view.dispatch({ selection: forward ? { anchor: m.start, head: m.end } : { anchor: m.end, head: m.start }, scrollIntoView: true, userEvent: 'select' });
    return true;
  };

  const newline = (view: EditorView): boolean => {
    view.dispatch(view.state.replaceSelection('\n'), { scrollIntoView: true, userEvent: 'input' });
    return true;
  };

  const attrs = new Compartment();
  const hint = new Compartment();
  let attributes: Extension = [];
  let placeholder: Extension = [];
  /** The dictation the last change to the text came from. */
  let lastDictation: number | null = null;

  const make = (doc: string, anchor: number): EditorState =>
    EditorState.create({
      doc,
      selection: { anchor: Math.min(anchor, doc.length) },
      extensions: [
        Prec.highest(
          EditorView.domEventHandlers({
            // An input method's Enter is neither a send nor a new line (WebKit says so only by the key code).
            keydown: (e) => (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) || hooks.keydown(e),
            paste: (e) => hooks.paste(e),
            // CodeMirror would take the whole line.
            copy: (_e, view) => view.state.selection.main.empty,
            cut: (_e, view) => view.state.selection.main.empty,
          }),
        ),
        keymap.of([
          { key: 'Enter', run: newline, shift: newline },
          { key: 'Alt-Enter', run: newline },
          { key: 'ArrowLeft', run: selectChip(false) },
          { key: 'ArrowRight', run: selectChip(true) },
          ...historyKeymap,
          // ⌘↵ is the box's, or the page's.
          ...standardKeymap.filter((k) => k.key !== 'Enter' && k.key !== 'Mod-Enter'),
        ]),
        history(),
        EditorView.lineWrapping,
        added,
        drawn,
        EditorView.inputHandler.of((view, from, to, typed) => {
          const space = view.state.field(added);
          if (space === null || from !== to || from !== space + 1 || !CLOSING.test(typed)) return false;
          view.dispatch({ changes: { from: space, to: from, insert: typed }, selection: { anchor: space + 1 }, userEvent: 'input.type' });
          return true;
        }),
        EditorView.clipboardOutputFilter.of((raw) => {
          const plain = plainMentions(raw);
          copied = { plain, raw };
          return plain;
        }),
        EditorView.clipboardInputFilter.of((pasted) => (copied && pasted === copied.plain ? copied.raw : pasted)),
        EditorView.updateListener.of((u) => {
          const head = u.state.selection.main.head;
          if (u.docChanged) lastDictation = u.transactions.at(-1)?.annotation(dictated) ?? null;
          if (u.docChanged) hooks.change(u.state.doc.toString(), head, !u.transactions.some((t) => t.annotation(quiet)));
          else if (u.selectionSet) hooks.caret(head);
        }),
        EditorView.contentAttributes.of({
          spellcheck: 'false',
          autocorrect: 'off',
          autocapitalize: 'off',
          writingsuggestions: 'false',
          'data-app-shortcuts': '',
        }),
        attrs.of(attributes),
        hint.of(placeholder),
        theme,
      ],
    });

  const view = new EditorView({ state: make(text, caret), parent });

  return {
    view,
    reset(next, to) {
      view.setState(make(next, to));
      hooks.change(next, view.state.selection.main.head, false);
    },
    edit(next, to, dictation) {
      const now = view.state.doc.toString();
      let from = 0;
      while (from < now.length && from < next.length && now[from] === next[from]) from++;
      let end = 0;
      while (end < now.length - from && end < next.length - from && now[now.length - 1 - end] === next[next.length - 1 - end]) end++;
      // 'input.type.compose' is the only user event CodeMirror's history always joins to the step before,
      // whatever the pause. Full isolation keeps typing from joining the dictation afterwards.
      const joins = dictation !== undefined && dictation === lastDictation;
      view.dispatch({
        changes: { from, to: now.length - end, insert: next.slice(from, next.length - end) },
        selection: { anchor: Math.min(to, next.length) },
        scrollIntoView: true,
        annotations: [
          quiet.of(true),
          Transaction.userEvent.of(joins ? 'input.type.compose' : 'input.external'),
          ...(dictation === undefined ? [] : [dictated.of(dictation), isolateHistory.of('full')]),
        ],
      });
    },
    pick(from, to, ref) {
      const link = mentionLink(ref);
      const after = view.state.sliceDoc(to, to + 1);
      const spaced = /\s/.test(after);
      const end = from + link.length;
      view.dispatch({
        changes: { from, to, insert: spaced ? link : `${link} ` },
        selection: { anchor: spaced ? end + (after === ' ' ? 1 : 0) : end + 1 },
        effects: spaced ? [] : addedSpace.of(end),
        scrollIntoView: true,
        userEvent: 'input.complete',
        // ⌘Z takes back the pick alone, whatever was typed around it.
        annotations: isolateHistory.of('full'),
      });
    },
    attributes(a) {
      attributes = EditorView.contentAttributes.of(Object.fromEntries(Object.entries(a).filter((e): e is [string, string] => e[1] !== null)));
      view.dispatch({ effects: attrs.reconfigure(attributes) });
    },
    placeholder(next) {
      placeholder = placeholderText(next);
      view.dispatch({ effects: hint.reconfigure(placeholder) });
    },
    destroy: () => view.destroy(),
  };
}

/** The box's own type and spacing; its heights are `.hmx-field`'s (styles.css). */
const theme = EditorView.theme({
  '&': { background: 'transparent', color: 'var(--text)', fontSize: 'calc(13px * var(--text-scale, 1))' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'inherit', lineHeight: 'calc(20px * var(--text-scale, 1))' },
  '.cm-content': { padding: '3px 0 0', caretColor: 'var(--text)' },
  '.cm-line': { padding: '0' },
  '.cm-placeholder': { color: 'var(--text-3)' },
});
