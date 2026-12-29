# File and folder icons

Mock: [option D on the canvas](https://claude.ai/artifact/Fvj5fEqARyPir7L1AkE7DJ#artboard-D-dark). Size: a small change.

## Why

Every file has the same grey page icon and every folder the same grey folder, in the Files view and in the `@` list. Icons by type, as in VS Code, make a row quick to find.

## Behaviour

- Files and folders get their vscode-icons icon in three places: the Files view's tree, the `@` list, and the chips above the message box.
- A file's icon goes by its full name first (`package.json`, `Cargo.lock`, `CLAUDE.md`), then its longest ending (`.spec.ts` before `.ts`). Case does not matter.
- A folder's icon goes by its name (`src`, `docs`, `tests`). Open folders in the tree use the open version. A folded chain (`src / app`) goes by its first folder, as in the mock.
- Anything not known gets the plain file or plain folder.
- Our own additions to their folder names: `phone` uses their mobile folder. `design` and `board` stay plain.
- Light themes use the light version of an icon where the set has one.
- In the tree the name keeps its git colour; the icon keeps its own colours. Today the icon takes the git colour too.
- Ignored files and dotfiles: the name stays dimmed, the icon does not.
- Icons are 16px in the tree and the `@` list, 14px in chips. An attached image that has a preview keeps the preview.
- Icons are decoration: the name is always beside them, so they are hidden from screen readers.

## Which icons

- Of the 1,860: about 90 kinds of file (common languages, config, docs, media, tools) and about 50 kinds of folder with their open versions; with the light-theme versions, 264 files, about 1 MB on disk. Adding one later is one file and one line.
- Taken from vscode-icons at commit `8c60a6654daeabd83da0924babfdcde1355d2e89`, unedited, with five exceptions: Markdown, licence, sound, C and C header are hard to see on dark themes, so dark themes get lightened copies, listed as changed. The plain page is too pale on light themes and gets a darker copy the same way.

## Licence

- The icons are CC BY-SA 4.0; hmux stays MIT. They live in their own folder with their own licence file: credit, link, source commit, and the list of changed icons.
- Changed icons stay CC BY-SA 4.0.
- Brand logos (Rust, Python, npm and others) keep their owners' terms. The licence file says so.
- The README and one line in Settings credit the vscode-icons team.

## Approaches

- **The real vscode-icons (chosen, D):** familiar and complete. Louder than the rest of hmux, fixed colours in every theme, and a licence that needs credit.
- **Our own coloured marks (B):** quieter and follows each theme, but we draw and maintain every icon.
- **Our own grey lines (A) or solid tiles (C):** A is hard to tell apart at 16px; C is busy in a long tree.
- **Catppuccin or Material icons:** MIT and simpler to take, but not the set that was wanted.

## Build notes

- SVG files in `ui/public/file-icons/`, shown with `<img>`. The app's security policy already allows its own images, only the icons on screen are loaded, and ids inside one SVG cannot clash with another.
- One pure function, name and folder flag in, icon name out, with its table in `ui/src/app/file-icon.ts`; one small component draws it. All three places use that component.
- A test checks that every icon named in the table exists on disk, and that no icon on disk is unused.
- `DESIGN.md`: file icons become a named exception to "colour is never decoration", with a pattern entry. Nothing else gains colour.

## Checks

- Unit: full name over ending, longest ending, case, unknown names, open folders, light versions, our own folder names.
- By eye in the real app: the tree, the `@` list and chips, at normal and narrow window widths, in Dark, Light and a mid-tone theme (Nord), looking for icons that disappear into the background.

## Not doing

The Git view, board diffs, open-file tabs, sent messages and the iPhone app keep what they have. No setting to choose an icon set.
