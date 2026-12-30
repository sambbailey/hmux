# hmux icon

The icon is a small white `>_` prompt in the top-left of an otherwise empty
near-black (`#16181d`) screen, framed by a rounded dark graphite bezel of equal
width on all sides. It reads as a terminal window waiting for input.

It was picked from the prompt round (P1 graphite), which kept the B3 bezel.
The sources are `p1-prompt-graphite.svg` in `design/icon-concepts/` and
`hmux.svg` here. The menu-bar tray glyph (`tray.svg`) is the same `>_` as a
one-colour template image.

The icon uses the macOS Big Sur+ grid: a 1024 canvas with an 824px rounded
square body (radius 185) centred on it, a graphite bezel with a soft rim highlight,
and a soft drop shadow. There's no text.

| File | What |
| --- | --- |
| `hmux.svg` → `hmux-1024.png` | App icon source. |
| `hmux-ios.svg` → `hmux-ios-1024.png` | iPhone app icon: the same, with the bezel out to the edge. Square and without alpha, because iOS rounds the corners. |
| `tray.svg` | Menu bar template glyph (black on transparent, 18pt): the `>_` prompt. |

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

## iPhone icon

Render `hmux-ios.svg` at 1024 with the Chrome command above (leave out
`--default-background-color`: the App Store refuses an icon with alpha), then
resize it with `sips` to each size in
`phone/gen/apple/Assets.xcassets/AppIcon.appiconset/Contents.json`.
Options considered: `docs/design/iphone-icon-mock.html`.

## hmux Dev icon

The dev flavour (`hmux Dev`, see `docs/dev-vs-prod.md`) uses the same icon
with an amber `DEV` pill in the bottom-right corner, so the two apps are easy
to tell apart in the Dock and the app switcher. `hmux-dev.svg` is `hmux.svg`
plus the badge; it renders to `hmux-dev-1024.png` and the set in
`src-tauri/icons-dev/` exactly as above (same Chrome command with
`hmux-dev.svg`, then `sips` into `src-tauri/icons-dev/` and `iconutil` for
`icon.icns`). The tray glyph is shared.
