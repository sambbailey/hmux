import { EditorView, languageFor, loadLanguage, makeState } from './cm';

const nothing = () => undefined;

/** The highlight class of the first piece of `text` in `src`, coloured as the file `path`. */
async function classOf(path: string, src: string, text: string): Promise<string> {
  const view = new EditorView({
    state: makeState(src, await loadLanguage(path), nothing, nothing),
    parent: document.body,
  });
  const span = [...view.contentDOM.querySelectorAll('.cm-line span')].find(
    (s) => s.textContent === text,
  );
  view.destroy();
  return span?.className ?? '';
}

describe('file languages', () => {
  beforeAll(() => void (Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList));

  it.each([
    ['ui/src/main.ts', 'TypeScript'],
    ['a/View.tsx', 'TSX'],
    ['ui/angular.json', 'JSON'],
    ['README.MD', 'Markdown'],
    ['src/lib.rs', 'Rust'],
    ['Cargo.toml', 'TOML'],
    ['Cargo.lock', 'TOML'],
    ['scripts/build.sh', 'Shell'],
    ['home/.zshrc', 'Shell'],
    ['phone/App.swift', 'Swift'],
    ['main.go', 'Go'],
    ['q.sql', 'SQL'],
    ['theme.scss', 'SCSS'],
    ['tsconfig.jsonc', 'JSON'],
    ['ui/.prettierrc', 'JSON'],
    ['Dockerfile', 'Dockerfile'],
    ['docker/Dockerfile.dev', 'Dockerfile'],
    ['.env.local', 'Properties files'],
    ['Info.plist', 'XML'],
    ['LICENSE', 'Plain text'],
    ['notes.zzz', 'Plain text'],
    ['a.b/constructor', 'Plain text'],
  ])('%s is %s', (path, name) => expect(languageFor(path).name).toBe(name));

  it('loads the language when asked, and nothing for plain text', async () => {
    expect((await loadLanguage('Cargo.toml'))?.language.name).toBe('toml');
    expect(await loadLanguage('LICENSE')).toBeNull();
  });

  it('gives JSON keys, strings and numbers a colour each', async () => {
    const src = '{ "key": "value", "n": 12 }';
    const [key, str, num] = await Promise.all(
      ['"key"', '"value"', '12'].map((t) => classOf('a.json', src, t)),
    );
    expect(key && str && num).toBeTruthy();
    expect(new Set([key, str, num]).size).toBe(3);
  });

  it('tells keywords, functions and types apart', async () => {
    const src = 'fn size(p: Pty) {}';
    const [kw, fn, type] = await Promise.all(
      ['fn', 'size', 'Pty'].map((t) => classOf('a.rs', src, t)),
    );
    expect(kw && fn && type).toBeTruthy();
    expect(new Set([kw, fn, type]).size).toBe(3);
  });

  it('colours TOML keys like JSON keys', async () => {
    const toml = await classOf('Cargo.toml', 'name = "hmux"', 'name');
    expect(toml).toBeTruthy();
    expect(toml).toBe(await classOf('a.json', '{"k": 1}', '"k"'));
  });
});
