# hmux icon

The icon is a simple terminal glyph: a bold white `>_` prompt on a near-black
(`#16181d`) inset screen, with a green done dot (`--st-done`, `#3ecf6e`) in the
top-right corner, framed by a rounded dark graphite bezel of equal width on
all sides.

It was picked from the bezel round (`design/icon-concepts/`, option B3, built
on S5). The sources are `b3-bezel-graphite.svg` there and `hmux.svg` here. The menu-bar
tray glyph (`tray.svg`) is the same `>_` and dot as a one-colour template image.

The icon uses the macOS Big Sur+ grid: a 1024 canvas with an 824px rounded
square body (radius 185) centred on it, a flat near-black fill, a faint rim highlight, and a soft drop shadow.
There's no text. The colours are the app's own tokens: `--st-running`,
`--st-needs-you` and `--st-done` from `ui/src/styles.css`, plus terracotta
`#d97757`.

| File | What |
| --- | --- |
| `hmux.svg` → `hmux-1024.png` | App icon source. |
| `tray.svg` | Menu bar template glyph (black on transparent, 18pt): two bars for the cards behind and an outlined front card with `>_`. |

The previous "Agmen" icons (the A monogram and its concepts) are in git history.

## Regenerating

`npx` was blocked in the agent sandbox, so the icons were rendered with
headless Chrome and resized with `sips`. `npx tauri icon` also works when it is
available.

```sh
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
# 1. render the SVG at 1024 on a transparent background
#    (page.html holds just <img src="hmux.svg" width=1024 height=1024>)
"$CH" --headless=new --default-background-color=00000000 --force-device-scale-factor=1 \
  --window-size=1024,1024 --screenshot=design/icon/hmux-1024.png page.html

# 2a. either let Tauri do the rest
npx tauri icon design/icon/hmux-1024.png   # then delete android/, ios/, Square*/StoreLogo
# 2b. or by hand
for s in 32 64 128; do sips -z $s $s design/icon/hmux-1024.png --out src-tauri/icons/${s}x${s}.png; done
sips -z 256 256 design/icon/hmux-1024.png --out src-tauri/icons/128x128@2x.png
sips -z 512 512 design/icon/hmux-1024.png --out src-tauri/icons/icon.png
sips -z 128 128 design/icon/hmux-1024.png --out ui/public/icon.png   # first-run card
# icon.icns: icon_{16,32,128,256,512}x…[@2x].png in hmux.iconset, then
iconutil -c icns hmux.iconset -o src-tauri/icons/icon.icns
# icon.ico: PNG-compressed entries at 16, 24, 32, 48, 64 and 256 (a few lines of Python)

# 3. tray, 1x and @2x: same Chrome command with tray.svg at 18x18 and
#    --force-device-scale-factor=1 / 2  ->  src-tauri/icons/tray/tray.png, tray@2x.png
```

The tray loads `tray@2x.png` through `tauri::include_image!` with
`icon_as_template(true)` (see `src-tauri/src/lifecycle.rs`). AppKit scales the
image to the menu bar height and tints it for light and dark bars. The
needs-you count still appears as the tray title next to the glyph.
