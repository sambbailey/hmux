# File and folder icons: build plan

**Spec:** `docs/superpowers/specs/2026-12-29-file-icons-design.md`. Built in one session on `feat/file-icons`.

### Task 1: Icons and licence

- [x] `ui/public/file-icons/`: the SVGs the table names, from vscode-icons at the pinned commit, under their own file names, plus `file_type_markdown_on_dark.svg` (lightened).
- [x] `ui/public/file-icons/LICENSE.md`: credit, CC BY-SA 4.0 link, commit, changed icons, brand logo note.

### Task 2: Name to icon

- [x] `ui/src/app/file-icon.ts`: `fileIcon(name: string, dir: boolean, open: boolean, light: boolean): string` returns the SVG's path; `allIcons(): string[]` lists every file the table can name.
- [x] `lightTheme` signal in `theme.ts`, set by `applyTheme`.
- [x] Unit tests: full name over ending, longest ending, case, unknown, open folder, light and on-dark versions, `phone`, a file called `constructor`, a dotfile, a trailing slash.
- [x] `scripts/file-icons.test.mjs` (in `pretest`): every icon named exists, none is unused, none holds a script or an outside link.

### Task 3: Use it

- [x] `hmx-file-icon` (`name`, `dir`, `open`, `size`): an `<img alt="">`.
- [x] Files tree (16px), `@` list (16px), chips (14px; image previews stay). The git colour rule for tree icons goes.

### Task 4: Credits, docs, checks

- [x] README and Settings › About credit; `DESIGN.md` exception and pattern.
- [x] Look at it in the running UI: tree, `@` list, chips; wide and narrow; Dark, Light, Nord.
- [x] Full suites once.
