# Board icon: active ticket count

## Why
The owner wants to see how much work is on the board without opening it, the way the bell shows unread notifications.

## Approaches
1. Reuse `BoardService.board()`. Rejected: it only loads while the board view is open.
2. A small `BoardCountService` (picked). It fetches `boardState` for the current project and refetches on `onBoardChanged` for that project.
3. A backend count endpoint. Rejected: it's more work and `boardState` is already cheap.

## Design
- Count: tickets with `state` in backlog, in_progress, blocked or review, and `!proposed` (parked drafts) and `!parentId` (subtasks). This matches the cards on the board.
- `BoardCountService.watch(ws: string | null)`: null (the home workspace) clears the count to 0. A switch cancels stale fetches with a sequence number. One `onBoardChanged` listener is kept for the session.
- Badge on the board icon: shared `.hmx-count-badge` in `styles.css`. It sits where the bell's badge does but is neutral: `hover-strong` fill, `text` digits, and a `pane-bg` ring. Amber is reserved for needs-you. Hidden at 0; shows 99+ above 99.
- Title: `Board (⌘B) · N active ticket(s)`. aria-label: `Board, N active tickets`.

## Non-goals
Per-column counts; counts for other projects.
