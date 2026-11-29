# Mavvy icon

The icon is a stack of agent tab cards, styled like cards in Apple Wallet. Two
grey cards peek out behind the front card, carrying the running (blue) and
needs-you (amber) status dots. The front card is a dark terminal with a green
done dot and a `>_` prompt whose cursor is Claude terracotta. Together they show
many agents, each with a status, and a terminal underneath.

It was picked from two rounds of concepts (`design/icon-concepts/`, round 2
option C1). The sources are `c1-tab-cards.svg` there and `mavvy.svg` here.

The icon uses the macOS Big Sur+ grid: a 1024 canvas with an 824px rounded
square body (radius 185) centred on it, a dark top-lit gradient
(`#2d323c` to `#15171c`), a faint top rim highlight, and a soft drop shadow.
There's no text. The colours are the app's own tokens: `--st-running`,
`--st-needs-you` and `--st-done` from `ui/src/styles.css`, plus terracotta
`#d97757`.

| File | What |
| --- | --- |
| `mavvy.svg` → `mavvy-1024.png` | App icon source. |
| `tray.svg` | Menu bar template glyph (black on transparent, 18pt): two bars for the cards behind and an outlined front card with `>_`. |

The previous "Agmen" icons (the A monogram and its concepts) are in git history.

## Regenerating

`npx` was blocked in the agent sandbox, so the icons were rendered with
headless Chrome and resized with `sips`. `npx tauri icon` also works when it is
available.

```sh
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
# 1. render the SVG at 1024 on a transparent background
#    (page.html holds just <img src="mavvy.svg" width=1024 height=1024>)
"$CH" --headless=new --default-background-color=00000000 --force-device-scale-factor=1 \
  --window-size=1024,1024 --screenshot=design/icon/mavvy-1024.png page.html

# 2a. either let Tauri do the rest
npx tauri icon design/icon/mavvy-1024.png   # then delete android/, ios/, Square*/StoreLogo
# 2b. or by hand
for s in 32 64 128; do sips -z $s $s design/icon/mavvy-1024.png --out src-tauri/icons/${s}x${s}.png; done
sips -z 256 256 design/icon/mavvy-1024.png --out src-tauri/icons/128x128@2x.png
sips -z 512 512 design/icon/mavvy-1024.png --out src-tauri/icons/icon.png
sips -z 128 128 design/icon/mavvy-1024.png --out ui/public/icon.png   # first-run card
# icon.icns: icon_{16,32,128,256,512}x…[@2x].png in Mavvy.iconset, then
iconutil -c icns Mavvy.iconset -o src-tauri/icons/icon.icns
# icon.ico: PNG-compressed entries at 16, 24, 32, 48, 64 and 256 (a few lines of Python)

# 3. tray, 1x and @2x: same Chrome command with tray.svg at 18x18 and
#    --force-device-scale-factor=1 / 2  ->  src-tauri/icons/tray/tray.png, tray@2x.png
```

The tray loads `tray@2x.png` through `tauri::include_image!` with
`icon_as_template(true)` (see `src-tauri/src/lifecycle.rs`). AppKit scales the
image to the menu bar height and tints it for light and dark bars. The
needs-you count still appears as the tray title next to the glyph.
