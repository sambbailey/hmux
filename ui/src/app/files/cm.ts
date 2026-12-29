/**
 * CodeMirror setup for the Files view. Loaded on demand (dynamic import) so the
 * editor stays out of the initial bundle. Colours are hmux theme tokens, so the
 * editor follows every theme without its own palette.
 */
import { EditorView, basicSetup } from 'codemirror';
import { EditorState, type Extension } from '@codemirror/state';
import { keymap } from '@codemirror/view';
import { indentWithTab } from '@codemirror/commands';
import {
  HighlightStyle,
  LanguageDescription,
  syntaxHighlighting,
  type LanguageSupport,
} from '@codemirror/language';
import { languages } from '@codemirror/language-data';
import { markdown } from '@codemirror/lang-markdown';
import { tags as t } from '@lezer/highlight';

export { EditorView, EditorState };

/** Files CodeMirror's own list misses: name pattern (lower case) -> language name in that list. */
const EXTRA: [RegExp, string][] = [
  [/\.(jsonc|json5|jsonl|ndjson|webmanifest|code-workspace)$/, 'JSON'],
  [/^\.(prettierrc|babelrc|eslintrc|swcrc|stylelintrc)$/, 'JSON'],
  [/^(cargo|uv|poetry)\.lock$/, 'TOML'],
  [/\.(zsh|fish|command)$|^\.(zshrc|zshenv|zprofile|bashrc|bash_profile|profile)$/, 'Shell'],
  [/^\.env(\..+)?$|^\.(editorconfig|npmrc|gitconfig|gitmodules)$/, 'Properties files'],
  [/^dockerfile\..+$|\.dockerfile$/, 'Dockerfile'],
  [/\.(plist|entitlements|storyboard|xib)$/, 'XML'],
  [/^(gemfile|rakefile|podfile|fastfile)$|\.(podspec|gemspec)$/, 'Ruby'],
  [/\.mdx$/, 'Markdown'],
  [/\.(svelte|astro)$/, 'HTML'],
];

function describe(path: string): LanguageDescription | null {
  const name = path.slice(path.lastIndexOf('/') + 1);
  const lower = name.toLowerCase();
  const extra = EXTRA.find(([re]) => re.test(lower))?.[1];
  if (extra) return languages.find((l) => l.name === extra) ?? null;
  return (
    LanguageDescription.matchFilename(languages, name) ??
    LanguageDescription.matchFilename(languages, lower)
  );
}

/** A display name for a file's language. */
export function languageFor(path: string): { name: string } {
  return { name: describe(path)?.name ?? 'Plain text' };
}

/** A file's language, fetched on first use; null for plain text or when it can't be loaded. */
export async function loadLanguage(path: string): Promise<LanguageSupport | null> {
  const lang = describe(path);
  if (!lang) return null;
  // Ours, so that code blocks inside Markdown are coloured too.
  if (lang.name === 'Markdown') return markdown({ codeLanguages: languages });
  try {
    return await lang.load();
  } catch {
    return null;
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

/** One colour per kind of word, the same in every language: the theme's --syn-* tokens. */
const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.modifier, t.tagName], color: 'var(--syn-kw)' },
  { tag: [t.string, t.regexp, t.monospace], color: 'var(--syn-str)' },
  { tag: [t.number, t.bool, t.null, t.atom, t.escape, t.unit, t.color], color: 'var(--syn-num)' },
  { tag: [t.propertyName, t.attributeName], color: 'var(--syn-prop)' },
  {
    tag: [
      t.function(t.variableName),
      t.function(t.propertyName),
      t.standard(t.variableName),
      t.macroName,
    ],
    color: 'var(--syn-fn)',
  },
  { tag: [t.typeName, t.className, t.namespace], color: 'var(--syn-type)' },
  { tag: t.variableName, color: 'var(--text)' },
  { tag: t.comment, color: 'var(--text-3)', fontStyle: 'italic' },
  { tag: t.processingInstruction, color: 'var(--text-3)' },
  { tag: t.heading, color: 'var(--text)', fontWeight: '600' },
  { tag: t.strong, color: 'var(--text)', fontWeight: '600' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: [t.link, t.url], color: 'var(--text)', textDecoration: 'underline' },
  { tag: t.inserted, color: 'var(--diff-add-fg)' },
  { tag: t.deleted, color: 'var(--diff-del-fg)' },
  { tag: t.invalid, color: 'var(--danger)' },
]);

/** A fresh editor state for a file's text. `onSave` runs on ⌘S; `onChange` on every edit. */
export function makeState(
  text: string,
  language: LanguageSupport | null,
  onSave: () => void,
  onChange: () => void,
): EditorState {
  const ext: Extension[] = [
    basicSetup,
    keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => (onSave(), true) }, indentWithTab]),
    theme,
    syntaxHighlighting(highlight),
    EditorView.updateListener.of((u) => {
      if (u.docChanged || u.selectionSet) onChange();
    }),
  ];
  if (language) ext.push(language);
  return EditorState.create({ doc: text, extensions: ext });
}
