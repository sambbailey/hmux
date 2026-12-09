# Plan-first tickets: design

Status: draft for approval. Date: 2026-12-09. Builds on `2026-12-09-plan-with-ai` (merged) and the epic pipeline (`2026-12-08-epic-pipeline-design.md`).

## Intent

The owner works AI-first. Today ⌘K → New ticket is a form (title first, then a list of next steps); "Plan with AI" is one option among six, needs a title, and opens a side panel beside the form. It feels like a form with a chat attached.

The owner wants the reverse: say a rough thought ("add commands to workspaces so it can run web, api… in the background"), talk it through with Claude the way the superpowers brainstorming skill works, agree a design, agree a concrete implementation plan, press Approve, and the ticket goes to In Progress with an agent that builds exactly that plan. No improvising, no invented code paths.

Why: the owner shapes and approves the implementation; agents execute it. The written plan is the contract.

## Goals

- ⌘K → New ticket opens a chat first. No title field; Claude writes the ticket.
- The chat follows the brainstorming flow: one question at a time, play back understanding, offer 2–3 approaches with a pick, short design, then a step-by-step implementation plan.
- Design and plan show in the chat as cards the owner can read and edit.
- **Approve** on the plan card creates/updates the ticket, locks the plan, and starts it (In Progress). For an epic, the plan's sub-tasks become the sub-tasks, each with its own steps.
- A fresh ticket agent builds from the written plan only, step by step, reporting each step done.
- If the plan is wrong mid-build, the agent stops and asks; the owner approves a plan change. Nothing outside the plan gets built.
- The reviewer checks the diff against the plan, step by step.
- The manual path stays: "Write it myself" opens today's form (title, description, done when, epic).

## Non-goals

- Depending on the superpowers plugin at runtime. Its prompt text is copied into hmux (see Approaches).
- The visual companion (browser mockups) from brainstorming.
- Changing how ticket agents run once started (worktrees, checks, merge) beyond following the plan.
- Non-Claude planners (Cursor) in this version.

## Anti-goals

- An agent building something the approved plan doesn't contain without the owner's OK.
- A plan that names files or functions nobody read.
- AI-first making the manual form worse or harder to reach.
- The plan living only in chat scrollback.

## Constraints

- UI: `docs/design/DESIGN.md`; theme tokens; reuse `.hmx-cmd*`, `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`; component CSS ≤ 7 kB. The larger quick-look scale from the plan-with-AI plan applies.
- A mock (canvas) is drawn and approved before UI is built; build it as drawn.
- Planner stays read-only (`REVIEWER_DISALLOWED_TOOLS`), boxed to its own ticket, hidden from the tab strip (existing `plan_of` pattern, `ticket_plans` table).
- Prompts are built into the binary (`include_str!`); nothing to install.
- Copied superpowers text keeps its MIT copyright notice next to the copied files.

## Approaches considered

1. **Load the superpowers plugin in hmux agents.** ACP sessions can load skills via `settingSources`. Cheapest, tracks upstream. Rejected: only works for users with the plugin installed, adds a dependency the owner doesn't want, and the skills write and commit files under `docs/superpowers/`, which fights the read-only planner.
2. **Copy the skills into hmux's own prompts (chosen).** `brainstorming` (~2.8k words), `writing-plans` (~1.6k), `executing-plans` (~3k) adapted: "write a spec file and commit" becomes "save to the ticket"; "ask your human partner to approve" becomes "show the card and wait for Approve"; subagent dispatch removed. Works for every hmux user; hmux owns the stages so the UI can show them. Cost: upstream improvements are copied by hand.
3. **Same agent plans then builds.** Rejected by the owner in favour of a fresh agent: the written plan must stand on its own and be the only input, which is what keeps the build honest.

## Decided (owner)

- Chat first from ⌘K; the form stays for manual users.
- The owner approves the implementation; Approve moves the ticket to In Progress.
- A fresh agent builds from the plan and sticks to it.
- Mid-build plan problems: stop and ask (brainstorming / executing-plans behaviour).
- Flow mirrors the brainstorming skill; its text is copied into hmux, no plugin dependency.

## My calls (not yet confirmed)

- **Stages:** Talk → Design → Plan → Approved → Building. Design is agreed in chat ("yes" to the design card; no button). Only the plan card has **Approve**, which starts the ticket. One explicit gate, matching "see the implementation and approve it".
- **Where the chat lives:** ⌘K New ticket grows the palette into the quick-look-sized dialog with the chat as the main column and the ticket (title, design, plan) as a side card filling in as Claude writes it. Esc keeps it as a Backlog ticket with its chat, reopenable from the board. Exact layout comes from the mock.
- **Ticket created early:** the first message creates a Backlog ticket (titled by Claude after its first reply), so nothing is lost if the dialog closes. Reuses the planner ↔ ticket link.
- **Storage:** two new ticket fields:
  - `design` (markdown, ≤ ~1 page).
  - `plan`: ordered steps `{ n, title, files: [path], change, check, status: todo|done|changed }`, plus `plan_approved_ms`.
- **Grounding check:** when the planner saves a plan, hmux checks every `files` path exists in the project (or is marked `new`). Missing paths are refused with a message to the planner, so invented files never reach the card.
- **Planner tools** (added to the existing `plan` MCP feature): `plan_save_design{markdown}`, `plan_save_steps{steps}`, plus the existing `plan_ticket_update` / `plan_add_subtask`. Each save is an undoable event like today's edits.
- **Agent prompt:** when `plan` is set, the ticket prompt replaces "goal + description" framing with the numbered plan and the copied executing-plans rules: do steps in order, nothing outside them, `ticket_step_done{n, note}` after each, `ticket_ask` (kind `plan_change`, with the proposed edit) when a step can't work as written. A plan change shows on the ticket as a card with Approve / Reply; Approve edits the plan and resumes.
- **Reviewer:** gets the plan and step notes; sends back any missing step or change outside the plan; work the plan didn't cover but is needed goes to `review_raise_ticket`.
- **Existing "Plan with AI" on Backlog tickets** uses the same new planner prompt, so a manual ticket can still be planned later.
- **Epics:** the plan card shows sub-tasks with their steps. Approve creates the sub-tasks with their slice of the plan and starts the epic; the lead skips its own planning. This covers the epic pipeline Part 2 `together` and `approve` modes for tickets made this way.
- **Planner model setting** (owner asked for it): `planner_model: Option<String>` and `planner_effort: Option<String>` in the board config, beside `reviewer_model` / `reviewer_effort`, shown in Board settings with the same picker. Default `claude-opus-5-5` (planning quality matters most; ticket agents stay on their own model / advisor settings). `None` = hmux's Claude-tab default.
- **Mock:** `docs/design/plan-first-ticket-mock.html`, approved by the owner 2026-12-09. Build as drawn.
- **Prompt files:** `crates/hmux-runtime/src/tickets/prompts/{plan_chat,write_plan,execute_plan}.md` with `LICENSE-superpowers` beside them.

## Left to the builder

- Plan step JSON validation details and size caps.
- How the step list renders on the board card ("3/6").
- Migration shape for the new columns.
- Whether `ticket_step_done` reuses `ticket_progress` storage.

## Epic pipeline Part 2

Owner, 2026-12-09: Part 2's `together` and `approve` planning modes are rejected for now; this flow replaces them. Part 2, if built later, is only `me` (owner writes sub-tasks or imports a plan doc) and `auto` (lead plans and builds unattended).
