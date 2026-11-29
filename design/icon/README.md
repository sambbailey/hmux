# Mavvy icon

The icon was designed when the app was called *Agmen* (Latin for a column
of troops on the march: many agents moving together); it was kept through the
rename to Mavvy. The icon needs to read as a calm, native macOS dev tool, sit on a dark
UI, and stay legible at 16px.

All concepts share the macOS Big Sur+ grid: a 1024 canvas with an 824px rounded
square body (radius 185) centred on it, a dark top-lit gradient
(`#2b313d` to `#12151b`), a faint top rim highlight, and a soft drop shadow. There's no text.

| File | Concept |
| --- | --- |
| `concept-a-chevrons.svg` | **Column**: three stacked rank chevrons marching upward. The lead one is running blue and the followers fade. |
| `concept-b-pill-a.svg` | **Pill A**: an "A" built from stacked sidebar-row pills, with status dots in blue, amber and green. |
| `concept-c-cursors.svg` | **Herd of cursors**: a `>` prompt followed by a wedge of block cursors in the status colours. |
| `concept-d-monogram.svg` | **Monogram**: a tall chevron forms an "A", and a smaller blue chevron forms its crossbar. |
| `agmen.svg` → `agmen-1024.png` | **Chosen**: concept D, refined. The source for `npx tauri icon`. |
| `tray.svg` | Menu bar template glyph (black on transparent, 18pt). |

## Why D

- **Most distinctive.** A reads as a generic "scroll to top" or "upgrade"
  symbol. D is a monogram: you can see it's an *A*, and it also tells the
  story. The A is itself a rank chevron (the head of the column), and a second
  chevron marches inside it. "Agmen" was in the shape, not only in the name.
- **Survives 16px.** When rendered at 16px and 32px, D stays a clean "A" with a
  blue bar. B falls apart into blobs, and C becomes coloured noise.
- **Calm.** There's one accent colour, and it's the running blue that the app
  already uses. B and C use all three status colours, which looks busy in the
  Dock next to native apps.
- **Gives a good tray glyph.** The same two strokes become a single-colour
  template image with no extra drawing. The refinement adds a thin knockout
  where the blue chevron crosses the legs, so they interlock instead of
  overlapping flatly. The tray glyph drops the knockout: at 18px a sub-pixel
  gap antialiases to grey mush, while a solid overlap reads cleanly as an "A".

## Regenerating

```sh
# render (any SVG renderer works; resvg was used)
npx -y @resvg/resvg-js-cli design/icon/agmen.svg design/icon/agmen-1024.png
npx tauri icon design/icon/agmen-1024.png   # writes src-tauri/icons/*
# then delete the android/, ios/ and Square*/StoreLogo outputs (macOS-only app)

# tray: 1x and @2x
resvg -w 18 design/icon/tray.svg src-tauri/icons/tray/tray.png
resvg -w 36 design/icon/tray.svg src-tauri/icons/tray/tray@2x.png
# (headless Chrome also works: an <img> of tray.svg at 18x18 with
#  --default-background-color=00000000 and --force-device-scale-factor=1 / 2)
```

The tray loads `tray@2x.png` through `tauri::include_image!` with
`icon_as_template(true)` (see `src-tauri/src/lifecycle.rs`). AppKit scales the
image to the menu bar height and tints it for light and dark bars. The
needs-you count still appears as the tray title next to the glyph.
