# Theme picker → dropdown

## Why
The theme grid (10 thumbnail cards plus an All/Dark/Light filter) fills most of Settings → Appearance. The owner wants a compact control.

## Goals
- The Theme setting becomes one normal settings row: label and note on the left, a dropdown on the right, the same layout as Font size.
- Keep live preview and keep the System dark/light pair.

## Non-goals and anti-goals
- No colour swatches, thumbnails or group headers in the list.
- No new dropdown component. A one-off popover would break DESIGN.md ("always the class").

## Approaches
1. **Plain `hmx-select` with theme names (picked).** Smallest change. It reuses the existing dropdown and its keyboard preview.
2. Dropdown with a colour swatch per item. Easier to scan, but `hmx-select` would need a swatch slot.
3. Dropdown that opens a menu of mini thumbnails. This keeps the visual browse but brings back most of the size.

## Design
- `ThemePickerComponent` keeps its inputs and outputs (`value`, `pair`, `changed`, `pairChanged`, `previewed`, `previewEnded`), so `settings-panel` barely changes. Inside, the grid, cards and filter are replaced by one `hmx-select`.
- Options appear in `THEMES` order: System first, then the dark themes, then the light themes. Labels are names only. *(My call: the order already groups them.)*
- Preview uses `hmx-select`'s existing behaviour. Arrow keys while the list is open restyle the app. Esc, Tab or an outside click reverts. A pick saves. Hovering an item does not preview; that is how `hmx-select` already behaves. *(My call: hover preview is dropped.)*
- When System is chosen, the existing "System switches between [dark] and [light]" line shows under the row.
- The settings row changes from `row stack` to `row`. The note's "Hover to preview." becomes "Use ↑/↓ in the list to preview."
- Delete the now-unused `.hmx-theme-mini` CSS in `ui/src/styles.css` and the grid styles. Update the Theme picker entry in `docs/design/DESIGN.md`.
- Update `theme-picker.component.spec.ts` to cover the select, the preview passthrough and the System pair.

## Left to the builder
- Exact note copy. Whether the pair line sits inside the row or as a second row.
