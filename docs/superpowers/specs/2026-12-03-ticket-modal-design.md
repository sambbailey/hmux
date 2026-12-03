# Ticket and review panels as modals

## Intent
Opening a ticket on the board shows it in a docked side drawer (`min(440px, 42%)`), which squeezes the board and gives little room to read. Show it as a modal so there is more room and it reads clearly. It must look like the app's other dialogs.

## Goals
- Ticket drawer and review drawer open as centered modals.
- Reuse the shared modal frame already used by `settings-panel` and the expanded ticket editor: `.hmx-modal-backdrop` / `.hmx-modal` values from `ui/src/styles.css` (dim `rgba(0,0,0,.55)`, 32px padding, `--sidebar-bg` box, 14px radius, same shadow, fade and pop-in animations, reduced-motion respected).
- Board no longer shrinks when a ticket is open.

## Non-goals
- No new visual language, no change to head/body/foot contents or their styles.
- No change to ticket state logic, selection (`svc.select`), or the review/ticket split in `board.component.ts`.

## Behaviour
- Backdrop blocks clicks. Backdrop click closes. Esc closes (review drawer already handles Esc; add to ticket drawer). × button stays.
- Board is `inert` while a ticket is open, as for settings.

## Size
- Ticket modal: shared frame, `min(1000px, 100%)` x `min(720px, 100%)`.
- Review modal: wider, about `min(1100px, 100%)`, same height. (Builder's call on exact value; wider than ticket.)

## Approaches
1. **Restyle the existing drawer components via `DRAWER_STYLES` (chosen).** Smallest change, keeps both components and their specs.
2. New shared modal wrapper component around both drawers. More structure than this needs.
3. Angular CDK overlay. New dependency; the app has no CDK usage and its modals are plain fixed hosts.

## Left to the builder
- Exact review width; whether `.dialog` inner wrapper is needed inside each drawer host (settings-panel uses host as backdrop plus an inner `.dialog`).
- Update drawer and board specs that assume a docked panel; add tests for Esc and backdrop close.
