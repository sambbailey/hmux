# Claude tab: answering Claude's questions (AskUserQuestion) — Design (short)

*Date: 2026-12-01 · Status: approved by owner ("do it before the toasts")*

## Intent
In terminal Claude Code, `AskUserQuestion` shows a question dialog with options and tick boxes. In hmux's SDK Claude tab it arrives as a plain permission card ("AskUserQuestion", Allow / Reject): the owner can't pick or type an answer and Claude never gets one. Skills such as brainstorming rely on it, and "Use default settings" now loads those skills, so this matters.

## How the adapter does it (read from `claude-agent-acp` source, v0.93 in Zed's copy; confirm on the bundled v0.113 first)
- Only if the client's `initialize` advertises `clientCapabilities.elicitation.form`, the adapter turns AskUserQuestion into an ACP **`elicitation/create`** request (client-side request, needs a response) instead of a permission request.
- Params: `{ mode: "form", sessionId, toolCallId?, message, requestedSchema: { type: "object", properties } }`. Per question `i`:
  - `question_<i>`: single-select → `{ type: "string", title: header, description: question text (only when >1 question), oneOf: [{ const: label, title: label, description?, _meta?: { "_claude/askUserQuestionOption": { preview } } }] }`; multi-select → `{ type: "array", title, description, items: { anyOf: [...same options] } }`.
  - `question_<i>_custom`: `{ type: "string", title: "Other", description: "…" }` (optional free text).
  - One question → its text is `message`; several → `message` = "Please answer the following questions."
- Response: `{ action: "accept", content: { question_0: "label" | ["a","b"], question_0_custom: "text", … } }`, or `{ action: "decline" }` (= skipped; Claude is told the user skipped), or `{ action: "cancel" }` (aborts the tool call). Nothing is required.
- A subagent's question goes to that subagent's own session (our subagents/teammates are separate adapters, so it lands in their own tab).

## Decided
- Advertise `elicitation: { form: {} }` (exact shape per the bundled adapter) in `initialize`.
- Handle `elicitation/create` for `mode: "form"`: show a **question card** in the chat (where the permission card shows today), the tab state becomes "needs you" (same as a permission prompt: roll-up to the lead, banners, later toasts).
- The card renders generically from `requestedSchema` (so MCP-server elicitations that use simple fields also work): string `oneOf` → radio list; array `anyOf` → tick boxes; plain string → text box; titles, descriptions and option descriptions shown; an option's `preview` shown when focused/selected (monospace block). Buttons: **Submit** (accept with what's filled), **Skip** (decline). Esc / Stop on the tab = cancel.
- Unsupported schema shapes or `mode: "url"` → respond `decline` and show a one-line note in the chat ("Claude asked for input hmux can't show yet").
- An open question survives nothing: if the adapter restarts or the turn is cancelled, the card closes (answer `cancel` if still pending).
- Answers are conversation text: never logged.

## Approaches
- **Generic form card from the schema (picked)** — one component covers AskUserQuestion and simple MCP elicitations; follows the protocol.
- AskUserQuestion-only card parsing `question_<n>` keys — rejected: same work, narrower.
- Keep the permission card and inject answers some other way — not possible; the adapter only reads answers from the elicitation response.

## Left to the builder
- Exact `initialize` capability JSON (verify against the bundled adapter with a recorded fixture, like `src-tauri/tests/fixtures/acp/`).
- Card layout details; keyboard (↑/↓, space to tick, Enter to submit).
