import { fileIcon } from './file-icon';

const file = (name: string, light = false) => fileIcon(name, false, false, light).replace(/^file-icons\/|\.svg$/g, '');
const folder = (name: string, open = false, light = false) => fileIcon(name, true, open, light).replace(/^file-icons\/|\.svg$/g, '');

describe('fileIcon', () => {
  it('goes by the ending', () => {
    expect(file('main.rs')).toBe('file_type_rust');
    expect(file('board.component.ts')).toBe('file_type_typescript');
  });

  it('takes the whole name before the ending, and the longest ending', () => {
    expect(file('package.json')).toBe('file_type_npm');
    expect(file('other.json')).toBe('file_type_json');
    expect(file('at-mention.spec.ts')).toBe('file_type_testts');
    expect(file('index.d.ts')).toBe('file_type_typescriptdef');
  });

  it('ignores case', () => {
    expect(file('Cargo.lock')).toBe('file_type_cargo');
    expect(file('LICENSE', true)).toBe('file_type_license');
    expect(file('SHOT.PNG')).toBe('file_type_image');
  });

  it('gives anything unknown the plain icon', () => {
    for (const n of ['notes', 'a.unknown', 'constructor', 'x.toString', '.', '']) expect(file(n)).toBe('default_file');
    expect(folder('board')).toBe('default_folder');
    expect(folder('constructor', true)).toBe('default_folder_opened');
  });

  it('knows dotfiles', () => {
    expect(file('.gitignore')).toBe('file_type_git');
    expect(file('.env')).toBe('file_type_dotenv');
    expect(file('.env.local')).toBe('file_type_dotenv');
  });

  it('knows folders, open or not, from a path or with a last slash', () => {
    expect(folder('src')).toBe('folder_type_src');
    expect(folder('src', true)).toBe('folder_type_src_opened');
    expect(folder('/a/b/docs/')).toBe('folder_type_docs');
    expect(folder('phone')).toBe('folder_type_mobile');
  });

  it('never gives a file a folder icon, or the other way round', () => {
    expect(file('src')).toBe('default_file');
    expect(folder('main.rs')).toBe('default_folder');
  });

  it('uses the version made for the theme', () => {
    expect(file('main.rs', true)).toBe('file_type_light_rust');
    expect(file('a.css', true)).toBe('file_type_css');
    expect(file('README.md')).toBe('file_type_markdown_on_dark');
    expect(file('README.md', true)).toBe('file_type_markdown');
    expect(file('notes', true)).toBe('default_file_on_light');
    expect(folder('node_modules', false, true)).toBe('folder_type_light_node');
  });
});
