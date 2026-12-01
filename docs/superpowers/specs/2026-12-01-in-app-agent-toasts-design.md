# In-app toasts when an agent finishes or needs you — Design (short)

*Date: 2026-12-01 · Status: approved by owner*

## Intent
While hmux is the front app, the owner gets no notice when an agent in another workspace (or another tab) finishes: hmux asks for a macOS banner (`should_banner`: not pane-focused or app inactive), but macOS does not show banners for the frontmost app. Show an in-app toast instead.

## Decided
- **When:** hmux is active and an agent the owner is *not* looking at gets an alert (Finished / Needs you) — any workspace, or another tab of the same one. Applies to terminal Claude Code tabs and SDK Claude tabs (both go through the banner path).
- **What:** the existing bottom toast (`app.component.ts` `toast`), same title/body as the banner (e.g. "Remux · backend — Finished"). Clickable: jumps to that agent (switching workspace). Needs-you toasts use the amber status colour; finished uses done.
- **Stacking:** up to 3 visible, newest last; each auto-hides after 6 s or on dismiss/click. The update toast keeps working alongside.
- **App in the background:** the macOS banner as today (no toast).
- **Settings:** governed by the existing Banners switch (off → no toasts either). Sound follows the existing Sound setting only for macOS banners (toasts are silent).
- Never both a banner and a toast for one alert.

## Approaches
- **In-app toast when active, banner when not (picked)** — works with macOS's frontmost-app rule; reuses the toast.
- Force macOS banners while frontmost (notification delegate `willPresent`) — rejected: needs native delegate work in Tauri, and a system banner over the app is noisier than an in-app toast.

## Left to the builder
- How the backend tells the UI (e.g. a `toast` / `agent-alert` event carrying agent id, title, body, kind) vs. the UI deriving it from status events.
- Toast stack layout details.
