# Theme picker → swatch list

## Why
The owner found the card grid too big and the dropdown (shipped 2026-12-15) unappealing: it hides the colours. The swatch list keeps colours visible at about a third of the grid's height. Approved mock: `docs/design/theme-swatch-list-mock.html`.

## Approaches
1. Swatch list (picked): two-column rows, each a small colour chip and the theme name.
2. Colour tiles: most compact, but themes are identified by colour alone.
3. Smaller thumbnails: keeps full previews, still the biggest.
4. Current theme plus a popover: tidy, but browsing takes an extra click.

## Design (as in the mock)
- The Theme row is `row stack` again: label and note, then the list. The note goes back to "Hover to preview."
- The list is a `radiogroup` in a 2-column grid. Order: System on its own row; a "Dark" caption, then the dark themes; a "Light" caption, then the light themes. Labels and order come from `THEMES`.
- Each option (`role=radio`, 32px tall, radius 6): a 44×20 swatch, the name, and a ✓ when selected. The swatch is the theme's terminal `background` with four bars (red, green, yellow, blue) from `TERMINAL_THEMES`, so new themes get swatches automatically. System shows its dark and light pair, split diagonally.
- States: selected = `selected` fill, `text` colour, ✓. Hover = `hover` fill. Keyboard focus = the accent halo (as before).
- Behaviour (restored from the grid): hovering or focusing an option previews the whole app. Click, Enter or Space saves. Leaving the list, or Esc, reverts. Arrows move between options (Left/Right ±1, Up/Down ±2), and Home/End jump to the ends. One tab stop (the saved theme). The System pair line stays as is.
- Shared swatch CSS goes in `styles.css` as `.hmx-theme-swatch`. Swatch colours are data bindings (`[style.background]`), not literals.
- Update DESIGN.md's Theme picker entry and keep the mock.

## Non-goals
No filter, no thumbnails, no group-by-family.
