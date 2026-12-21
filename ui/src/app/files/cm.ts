/**
 * CodeMirror setup for the Files view. Loaded on demand (dynamic import) so the
 * editor stays out of the initial bundle. Colours are hmux theme tokens, so the
 * editor follows every theme without its own palette.
 */
import { EditorView, basicSetup } from 'codemirror';
import { EditorState, type Extension } from '@codemirror/state';
import { keymap } from '@codemirror/view';
import { indentWithTab } from '@codemirror/commands';
import { HighlightStyle, syntaxHighlighting, type LanguageSupport } from '@codemirror/language';
import { tags as t } from '@lezer/highlight';
import { javascript } from '@codemirror/lang-javascript';
import { css } from '@codemirror/lang-css';
import { html } from '@codemirror/lang-html';
import { json } from '@codemirror/lang-json';
import { markdown } from '@codemirror/lang-markdown';
import { rust } from '@codemirror/lang-rust';
import { python } from '@codemirror/lang-python';
import { yaml } from '@codemirror/lang-yaml';

export { EditorView, EditorState };

/** Language support and a display name for a file path. */
export function languageFor(path: string): { name: string; support: LanguageSupport | null } {
  const ext = path.toLowerCase().split('.').pop() ?? '';
  switch (ext) {
    case 'ts':
    case 'mts':
    case 'cts':
      return { name: 'TypeScript', support: javascript({ typescript: true }) };
    case 'tsx':
      return { name: 'TypeScript JSX', support: javascript({ typescript: true, jsx: true }) };
    case 'js':
    case 'mjs':
    case 'cjs':
      return { name: 'JavaScript', support: javascript() };
    case 'jsx':
      return { name: 'JavaScript JSX', support: javascript({ jsx: true }) };
    case 'css':
    case 'scss':
      return { name: 'CSS', support: css() };
    case 'html':
    case 'htm':
      return { name: 'HTML', support: html() };
    case 'json':
      return { name: 'JSON', support: json() };
    case 'md':
    case 'markdown':
      return { name: 'Markdown', support: markdown() };
    case 'rs':
      return { name: 'Rust', support: rust() };
    case 'py':
      return { name: 'Python', support: python() };
    case 'yml':
    case 'yaml':
      return { name: 'YAML', support: yaml() };
    default:
      return { name: 'Plain text', support: null };
  }
}

const theme = EditorView.theme({
  '&': {
    height: '100%',
    color: 'var(--text-2)',
    backgroundColor: 'var(--pane-bg)',
    fontSize: 'calc(12.5px * var(--text-scale, 1))',
  },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.6' },
  '.cm-content': { caretColor: 'var(--text)', padding: '10px 0' },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--text)' },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, ::selection':
    {
      backgroundColor: 'var(--hover-strong) !important',
    },
  '.cm-activeLine': { backgroundColor: 'var(--selected)' },
  '.cm-gutters': { backgroundColor: 'var(--pane-bg)', color: 'var(--text-3)', border: 'none' },
  '.cm-activeLineGutter': { backgroundColor: 'transparent', color: 'var(--text-2)' },
  '.cm-lineNumbers .cm-gutterElement': { padding: '0 12px 0 16px' },
  '.cm-foldGutter .cm-gutterElement': { color: 'var(--text-3)' },
  '.cm-matchingBracket, .cm-nonmatchingBracket': {
    backgroundColor: 'var(--hover-strong)',
    outline: 'none',
  },
  '.cm-selectionMatch': { backgroundColor: 'var(--selected)' },
  '.cm-searchMatch': {
    backgroundColor: 'color-mix(in srgb, var(--st-needs-you) 22%, transparent)',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    backgroundColor: 'color-mix(in srgb, var(--st-needs-you) 40%, transparent)',
  },
  '.cm-panels': {
    backgroundColor: 'var(--surface)',
    color: 'var(--text)',
    borderTop: '1px solid var(--border)',
  },
  '.cm-panels.cm-panels-top': { borderBottom: '1px solid var(--border)' },
  '.cm-panel input, .cm-panel button': { fontFamily: 'inherit', fontSize: '12px' },
  '.cm-tooltip': {
    backgroundColor: 'var(--pop-bg)',
    border: '1px solid var(--border)',
    color: 'var(--text)',
  },
  '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'var(--selected)',
    color: 'var(--text)',
  },
});

/** Neutral first: keywords bright, strings and numbers in the theme's quiet tints, comments muted. */
const highlight = HighlightStyle.define([
  {
    tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword, t.definitionKeyword],
    color: 'var(--text)',
  },
  { tag: [t.string, t.special(t.string), t.regexp], color: 'var(--diff-add-fg)' },
  { tag: [t.number, t.bool, t.null, t.atom], color: 'var(--tool-run)' },
  {
    tag: [t.comment, t.lineComment, t.blockComment, t.docComment],
    color: 'var(--text-3)',
    fontStyle: 'italic',
  },
  { tag: [t.typeName, t.className, t.namespace], color: 'var(--ident-home)' },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: 'var(--text)' },
  { tag: [t.heading], color: 'var(--text)', fontWeight: '600' },
  { tag: [t.link, t.url], color: 'var(--text)', textDecoration: 'underline' },
  { tag: [t.tagName, t.attributeName], color: 'var(--ident-home)' },
  { tag: t.invalid, color: 'var(--danger)' },
]);

/** A fresh editor state for a file's text. `onSave` runs on ⌘S; `onChange` on every edit. */
export function makeState(
  text: string,
  path: string,
  onSave: () => void,
  onChange: () => void,
): EditorState {
  const lang = languageFor(path).support;
  const ext: Extension[] = [
    basicSetup,
    keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => (onSave(), true) }, indentWithTab]),
    theme,
    syntaxHighlighting(highlight),
    EditorView.updateListener.of((u) => {
      if (u.docChanged || u.selectionSet) onChange();
    }),
  ];
  if (lang) ext.push(lang);
  return EditorState.create({ doc: text, extensions: ext });
}
