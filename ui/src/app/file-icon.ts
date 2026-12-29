/**
 * Which vscode-icons icon a file or folder gets, by its name. The SVGs are in
 * `public/file-icons` (licence and credit there). To add one: put its SVG
 * there and its name here; `scripts/file-icons.test.mjs` checks the two agree.
 */

/** Icon → the whole file names it is for, in lower case. */
const NAMES: Record<string, string> = {
  agents: 'agents.md',
  angular: 'angular.json',
  bazel: 'build.bazel workspace.bazel module.bazel',
  bun: 'bun.lock bun.lockb bunfig.toml',
  cargo: 'cargo.toml cargo.lock',
  claude: 'claude.md claude.local.md .claude.json',
  cmake: 'cmakelists.txt',
  codeowners: 'codeowners',
  deno: 'deno.json deno.jsonc deno.lock',
  docker: 'dockerfile .dockerignore compose.yml compose.yaml docker-compose.yml docker-compose.yaml containerfile',
  dotenv: '.env',
  editorconfig: '.editorconfig',
  eslint: '.eslintrc .eslintrc.json .eslintrc.js .eslintrc.cjs eslint.config.js eslint.config.mjs eslint.config.ts',
  gemini: 'gemini.md',
  git: '.gitignore .gitattributes .gitmodules .gitkeep .gitconfig',
  gitlab: '.gitlab-ci.yml',
  jest: 'jest.config.js jest.config.ts',
  jsconfig: 'jsconfig.json',
  license: 'license license.md license.txt license-mit license-apache licence licence.md copying notice',
  maven: 'pom.xml',
  nginx: 'nginx.conf',
  node: '.nvmrc .node-version',
  npm: 'package.json package-lock.json .npmrc .npmignore',
  playwright: 'playwright.config.ts playwright.config.js',
  pnpm: 'pnpm-lock.yaml pnpm-workspace.yaml',
  poetry: 'poetry.lock',
  postcss: 'postcss.config.js postcss.config.mjs postcss.config.cjs',
  prettier: '.prettierrc .prettierrc.json .prettierignore prettier.config.js prettier.config.mjs',
  robots: 'robots.txt',
  tailwind: 'tailwind.config.js tailwind.config.ts tailwind.config.mjs',
  tauri: 'tauri.conf.json',
  tsconfig: 'tsconfig.json tsconfig.app.json tsconfig.spec.json tsconfig.base.json tsconfig.node.json',
  uv: 'uv.lock',
  vite: 'vite.config.ts vite.config.js vite.config.mts',
  vitest: 'vitest.config.ts vitest.config.js vitest.config.mts',
  yarn: 'yarn.lock .yarnrc .yarnrc.yml',
};

/** Icon → the endings it is for, without the first dot. The longest that fits a name wins. */
const ENDINGS: Record<string, string> = {
  applescript: 'applescript scpt',
  astro: 'astro',
  audio: 'wav mp3 ogg flac m4a aac aiff',
  bat: 'bat cmd',
  binary: 'bin exe dll so dylib o a',
  c: 'c',
  cert: 'crt cer pem',
  cheader: 'h',
  config: 'conf cfg plist entitlements properties',
  cpp: 'cpp cc cxx',
  cppheader: 'hpp hh hxx',
  csharp: 'cs',
  css: 'css',
  csv: 'csv tsv',
  db: 'db',
  dotenv: 'env env.local env.example env.development env.production env.test',
  elixir: 'ex exs',
  excel: 'xls xlsx',
  favicon: 'ico icns',
  font: 'woff woff2 ttf otf',
  go: 'go',
  gradle: 'gradle gradle.kts',
  graphql: 'graphql gql',
  haskell: 'hs',
  html: 'html htm',
  image: 'png jpg jpeg gif webp avif bmp tiff heic',
  ini: 'ini',
  java: 'java',
  js: 'js mjs cjs',
  json: 'json jsonc json5 jsonl ndjson webmanifest',
  jupyter: 'ipynb',
  key: 'key pub',
  kotlin: 'kt kts',
  less: 'less',
  log: 'log',
  lua: 'lua',
  map: 'map',
  markdown: 'md markdown',
  mdx: 'mdx',
  nix: 'nix',
  objectivec: 'm mm',
  patch: 'patch diff',
  pdf: 'pdf',
  perl: 'pl pm',
  php: 'php',
  powerpoint: 'ppt pptx',
  powershell: 'ps1',
  prisma: 'prisma',
  protobuf: 'proto',
  python: 'py pyi',
  r: 'r',
  reactjs: 'jsx',
  reactts: 'tsx',
  ruby: 'rb',
  rust: 'rs',
  scala: 'scala',
  scss: 'scss sass',
  shell: 'sh bash zsh fish',
  sql: 'sql',
  sqlite: 'sqlite sqlite3',
  svelte: 'svelte',
  svg: 'svg',
  swift: 'swift',
  terraform: 'tf tfvars',
  testjs: 'spec.js test.js spec.mjs test.mjs spec.jsx test.jsx',
  testts: 'spec.ts test.ts spec.tsx test.tsx',
  text: 'txt',
  toml: 'toml',
  typescript: 'ts mts cts',
  typescriptdef: 'd.ts',
  video: 'mp4 mov webm mkv avi',
  vim: 'vim',
  vue: 'vue',
  wasm: 'wasm wat',
  word: 'doc docx',
  xcode: 'pbxproj xcconfig xcscheme xcworkspacedata',
  xml: 'xml xsl',
  yaml: 'yaml yml',
  zig: 'zig',
  zip: 'zip gz tar tgz bz2 xz 7z dmg',
};

/** Icon → the folder names it is for, in lower case. `phone` is hmux's own addition; the rest are theirs. */
const FOLDERS: Record<string, string> = {
  android: 'android',
  api: 'api apis',
  app: 'app apps',
  asset: 'assets',
  audio: 'audio sounds',
  binary: 'bin',
  cargo: 'crates .cargo',
  claude: '.claude',
  client: 'client clients',
  component: 'components component',
  config: 'config configs conf .config',
  coverage: 'coverage',
  css: 'css',
  cursor: '.cursor',
  db: 'db database',
  dist: 'dist build out target',
  docker: 'docker .docker',
  docs: 'docs doc',
  e2e: 'e2e',
  fonts: 'fonts font',
  frontend: 'ui frontend front-end gui',
  git: '.git',
  github: '.github',
  helper: 'helpers helper utils util',
  hook: 'hooks hook',
  images: 'images image img icons',
  include: 'include',
  ios: 'ios',
  library: 'lib libs',
  locale: 'locales locale i18n',
  log: 'logs log',
  macos: 'macos',
  middleware: 'middleware',
  mobile: 'mobile phone',
  mock: 'mocks mock __mocks__ fixtures',
  model: 'models model',
  module: 'modules module',
  node: 'node_modules',
  package: 'packages package pkg',
  plugin: 'plugins plugin',
  public: 'public',
  route: 'routes route',
  script: 'scripts script',
  server: 'server servers',
  shared: 'shared common',
  src: 'src source sources',
  style: 'styles style',
  temp: 'tmp temp',
  template: 'templates template',
  test: 'tests test __tests__ spec specs',
  theme: 'themes theme',
  tools: 'tools tool',
  video: 'video videos',
  view: 'views view',
  vscode: '.vscode',
  www: 'web www',
};

/** Files with a second icon for light themes. */
const LIGHT = 'agents astro codeowners config db font gradle ini jsconfig js json mdx pnpm prettier prisma reactjs rust testjs toml vite vitest yaml';
const LIGHT_FOLDERS = 'cursor fonts node';
/** Files with a second icon, ours, for dark themes: the original is too dark to see there. */
const ON_DARK = 'audio c cheader license markdown';

const byName = (table: Record<string, string>) =>
  new Map(Object.entries(table).flatMap(([icon, names]) => names.split(' ').map((n): [string, string] => [n, icon])));
const names = byName(NAMES);
const endings = byName(ENDINGS);
const folders = byName(FOLDERS);
const light = new Set(LIGHT.split(' '));
const lightFolders = new Set(LIGHT_FOLDERS.split(' '));
const onDark = new Set(ON_DARK.split(' '));

const path = (file: string) => `file-icons/${file}.svg`;

function fileKind(name: string): string | undefined {
  const whole = names.get(name);
  if (whole) return whole;
  for (let dot = name.indexOf('.'); dot >= 0; dot = name.indexOf('.', dot + 1)) {
    const icon = endings.get(name.slice(dot + 1));
    if (icon) return icon;
  }
  return undefined;
}

/** The icon's path for a file or folder called `name` (or a path to it; a last `/` is fine). */
export function fileIcon(name: string, dir: boolean, open: boolean, lightTheme: boolean): string {
  const last = (name.split('/').filter(Boolean).pop() ?? '').toLowerCase();
  if (dir) {
    const icon = folders.get(last);
    const end = open ? '_opened' : '';
    if (!icon) return path(`default_folder${end}`);
    return path(`folder_type_${lightTheme && lightFolders.has(icon) ? 'light_' : ''}${icon}${end}`);
  }
  const icon = fileKind(last);
  // The plain page has a darker copy, ours, for light themes.
  if (!icon) return path(lightTheme ? 'default_file_on_light' : 'default_file');
  if (lightTheme) return path(`file_type_${light.has(icon) ? 'light_' : ''}${icon}`);
  return path(`file_type_${icon}${onDark.has(icon) ? '_on_dark' : ''}`);
}

/** Every icon file the tables can ask for (for the check that they are all there). */
export function allIcons(): string[] {
  const out = new Set<string>();
  for (const lightTheme of [false, true]) {
    for (const n of ['', ...names.keys(), ...[...endings.keys()].map((e) => `x.${e}`)]) out.add(fileIcon(n, false, false, lightTheme));
    for (const open of [false, true]) for (const n of ['', ...folders.keys()]) out.add(fileIcon(n, true, open, lightTheme));
  }
  return [...out].sort();
}
