# Research: cheaper non-Claude ticket workers + Claude Opus 5.5 reviewer

Date: 2026-12-04. Status: research only, nothing built. Question: can ticket agents
("workers") run on a cheaper model or agent (e.g. Cursor Composer 2.5 over ACP) while
an Opus 5.5 reviewer passes or sends back the work?

## Summary and recommendation

**Spike first.** Technically feasible, cheaper than expected to build, but the cost
case for Composer specifically is weak or negative today.

- Protocol: yes. hmux already sends `mcpServers` (stdio `hmux-hook mcp`) in
  `session/new`; ACP requires agents to support stdio MCP. Verified on this machine:
  both `cursor-agent acp` and `grok agent stdio` spawned a dummy "hmux" MCP server
  hmux-style with its env intact (Grok also listed its tools).
- Model choice: works through the standard `configOptions` / `session/set_config_option`
  path hmux already uses. **Standard (non-Fast) Composer 2.5 is selectable** if the
  client sends `clientCapabilities._meta.parameterizedModelPicker: true` in `initialize`
  (undocumented Cursor opt-in; Zed sends it since 1.8.2). Then `model` = `composer-2.5`
  plus a separate `fast` option (`false`/`true`). Verified on this machine without a
  prompt (see Evidence 3, "Standard Composer over ACP"). That the backend then bills
  standard is **UNVERIFIED** (needs one prompt).
- Reviewer: T-49 has landed on master (b1b2c51) with `reviewer_model` etc. Reuse
  as-is. The reviewer stays a Claude tab, and the worker kind is a separate setting.
- **Cost (revised):** the earlier "Fast only" result was a client-capability issue,
  not a hard limit. Without the opt-in, Cursor's ACP lists one default variant per model
  (`composer-2.5[fast=true]` for this account) and rejects `[fast=false]`. With the
  opt-in, standard Composer ($0.50 in / $2.50 out per M, 4x cheaper than Sonnet 5.5 per
  token) is selectable. Fast is $3 / $15, above Sonnet 5.5 ($2 / $10). Forum reports
  (Jul to Oct 2026) say Cursor ACP has silently run Fast despite a non-Fast pick; staff
  confirmed one such bug. So measure on the dashboard before trusting it. Usage inside
  the plan's weekly pool has no per-token charge, so the real saving depends on the
  owner's plans (see Open questions).
- Cheapest real lever today, with no new code: Advisor mode / `model` =
  `claude-sonnet-5-5` or `claude-haiku-5-5` for workers + T-49 reviewer on Opus 5.5.
  Measure that first; it gives the same "cheap worker, strong reviewer" shape on the
  existing Claude-only path.
- Vendor landscape is moving: Cursor became "Grok Build" (xAI) on 2026-11-30
  (third-party reports). cursor.com/docs now 308-redirects to docs.grok.com: that
  redirect is the real successor docs, not an unrelated page. On this machine, `agent` is
  now the Grok Build TUI (grok 1.0.97); the legacy Cursor CLI is `cursor-agent`
  2026.11.22. Any integration targets a CLI in mid-rebrand.

Size of a "per-ticket worker agent kind" setting: **medium** (about 1 to 2 tickets),
mostly launch abstraction, mode mapping, and hiding Claude-only UI. No change to the
ticket engine, MCP server, or reviewer.

## Evidence

### 1. Code: where hmux assumes Claude

Legend: **U** = works unchanged for any ACP agent, **A** = needs an abstraction,
**H** = Claude-only, hide or skip for other agents.

| Place | What it assumes | Class |
|---|---|---|
| `src-tauri/src/acp_runtime/launch.rs:16` `ADAPTER_NAME = "claude-agent-acp"`; `:122-144` `adapter_spec` | Program is the bundled adapter; needs `find_claude` (`:100`) and sets `CLAUDE_CODE_EXECUTABLE` (`:138`); `LaunchError::ClaudeNotInstalled` | **A**: per-kind launch spec (program + args + env + "installed?" check) |
| `launch.rs:19` `HMUX_ACP_ADAPTER` override (Dev/QA only, `:113`) | Can point at any binary but passes no args (`agent acp` needs `acp`) | Spike lever; needs args support or a wrapper script |
| `launch.rs:80` `scrub_env` | Strips `CLAUDE*`/`ANTHROPIC*`/`HMUX_*`/`TMUX*` | **U** (keeps `CURSOR_API_KEY`/`XAI_API_KEY`) |
| `scripts/fetch-acp-adapter.sh` | Pins and bundles claude-agent-acp 0.113.0 | **U** for Claude; other agents are user-installed (no bundling, licence-safe) |
| `acp_runtime/mod.rs:~1486-1490` `initialize` | Standard ACP; `fs`/`terminal` false, `elicitation.form` | **U** |
| `mod.rs:~2836-2848` capability read | `loadSession` standard; `_meta.steering.supported`, `_meta.claudeCode.promptQueueing` default false | **U** (Claude extras degrade off) |
| `subagents.rs:416-457` `mcp_servers()` | stdio server `hmux-hook mcp` with env token/role/features | **U**, verified with Cursor and Grok (see Spike) |
| `subagents.rs:234-271` `session_meta`, `mod.rs:3545-3552` `session_options_meta` | `_meta.claudeCode.options` (`settingSources`, `allowedTools: mcp__hmux__*`, `disallowedTools` Agent/Task/...) | **H**: other agents ignore it. Consequences: hmux MCP tools may raise permission cards; the worker's own built-in subagents are not disabled (`allow_subagents` not enforced) |
| `tickets/config.rs:23-31` `PermissionMode::acp_id` → `default`/`acceptEdits`/`bypassPermissions`; `mod.rs:3120-3141` `set_mode` | Claude mode ids | **A**: Cursor modes are `agent`/`plan`/`ask` (verified); `bypassPermissions` fails. `mod.rs:~2791` tolerates a SetMode error (stays in adapter mode), so no crash, but no bypass either |
| `mod.rs:3150-3270` `apply_next` / remembered picks | Generic `configOptions`: `category` `model`, `thought_level` | **U** for mechanism; **A** for values: Claude model ids (`config.rs:64-67` advisor defaults, `claude_effort`) are invalid for Cursor (ids like `composer-2.5[fast=true]`). Cursor has no `thought_level` option (effort is baked into the model id); Grok has `reasoning_effort` (category `thought_level`) |
| `tickets/host.rs:164-180` `create_ticket_tab` | `AgentKind::Acp`, StartPicks mode/model/effort from board config | **A**: add worker kind; pick agent-appropriate mode/model |
| `tickets/host.rs` `set_model` / advisor escalation (`config.rs:83-95`, `:175-190`) | Escalates by switching model id in the same session | **A/H**: escalation to an Opus id inside a Cursor session would pick Cursor's Opus (billed by Cursor), not hmux's Claude. Disable advisor for non-Claude workers, or escalate by handing back to a Claude tab |
| `tickets/engine.rs:481-488` permission timer | Skips timer under bypass | **U** |
| `mod.rs:2617-2640` `session/request_permission` | Standard ACP options/outcome | **U** |
| `mod.rs:~2597` `auth/status_update`, `:2796` `AUTH_REQUIRED -32000` | Generic auth errors; but `auth.rs:124` runs `claude auth status`/login | **A** (login UI per kind: `cursor-agent login`, `grok login`, or API key) |
| `blocks.rs:151, :239` `_meta.claudeCode.parentToolUseId` / `toolName` | Tool names (Bash/Edit/Write) for rendering, nested subagent calls | **A** small: fall back to ACP `kind`/`title` (degraded icons/diffs) |
| `elicit.rs:10` `_claude/askUserQuestionOption` preview | Claude-only preview meta | **H** (optional) |
| `mod.rs:2572` `available_commands_update` | Standard; Cursor sends its own slash commands (verified) | **U** |
| `teams.rs`, `subagents.rs` spawn_agent/teams | Children spawned as Claude tabs via the same launch | **H** for v1: keep subagents/teams off for non-Claude workers |
| `acp_runtime/mcp.rs:198-207` `ticket_*` routing | Keyed on caller role + token, agent-neutral | **U** |
| `crates/hmux-hook/src/mcp.rs:72-110, :273` ticket tools | Plain MCP stdio server | **U** |
| `src-tauri/src/tab_mcp.rs:45` | `mcpServers` JSON for terminal Claude Code tabs | Not involved (ACP tabs only) |
| UI: `ui/src/app/model.ts`, `effort.ts`, `model-picker.component.ts`, `usage.ts`, `usage-meter`, `status.ts` (`ClaudeNotInstalled`), `new-agent-menu`, `board-settings.component.ts` | Claude model/effort lists, Claude usage meter, "Claude Code is not installed" | **A/H**: board settings needs "Worker agent: Claude / Cursor / ..." and a free-form or adapter-reported model list; hide Claude usage meter and effort for others |
| Hooks (`HookEvent`, eventlog) | Emitted by hmux runtime itself, not by Claude hooks | **U** |

Size: launch abstraction (S-M), mode mapping (S), model/effort values plus advisor
gating (S), auth/login state per kind (S-M), block rendering fallback (S), board
setting plus UI hiding (M). **Total: medium.**

### 2. Protocol (ACP)

- `session/new` takes `mcpServers`; "All Agents MUST support the stdio transport";
  http/sse are gated by `mcpCapabilities`.
  https://agentclientprotocol.com/protocol/session-setup
- Model and effort: Session Config Options (`category` `model`, `thought_level`,
  `mode`), set via `session/set_config_option`. They are preferred over Session Modes,
  which "will be removed in a future version".
  https://agentclientprotocol.com/protocol/session-config-options
- hmux already passes `mcpServers` in `session/new` and `session/load`
  (`mod.rs:~2863`, `~3114`) and already drives model and effort through config options.
- A non-Claude worker needs: stdio MCP (spec-mandatory), `session/request_permission`
  (or an auto-approve mode), `configOptions` with `category: model`, and ideally
  `loadSession` for restart/resume.

### 3. Cursor (now Grok Build) specifically

Verified locally (cursor-agent 2026.11.22, logged in; no prompt sent, no tokens spent):
- `cursor-agent acp`: `initialize` → `loadSession: true`,
  `mcpCapabilities {http: true, sse: true}`, `authMethods: [cursor_login]`.
- `session/new` with hmux-shaped stdio `mcpServers`: server spawned, env var
  delivered, MCP `initialize` + `notifications/initialized` received. `tools/list`
  was not seen within 5 s (probably lazy until the first prompt; **UNVERIFIED**).
- Modes: `agent`/`plan`/`ask` (also exposed as config option `mode`). No
  `bypassPermissions` mode id. CLI flags `--force`/`--yolo` and `--approve-mcps` exist;
  whether they apply under `acp` is **UNVERIFIED**.
- Models: `configOptions` id `model`, category `model`, about 55 values (Claude, GPT,
  Gemini, Grok, Kimi, GLM, ...). Account default was `claude-sonnet-5-5[...]`.
  `composer-2.5[fast=true]` set OK; `composer-2.5[fast=false]` and `composer-2.5`
  were rejected as "Invalid model value". That was the default "variants" picker mode;
  see next block.
- **Standard Composer over ACP** (re-tested 2026-12-04, no prompt sent; both
  `cursor-agent` 2026.11.22 and the Zed-downloaded CLI 2026.12.02-502dfb4 at
  `~/Library/Application Support/Zed/external_agents/registry/cursor/`; run with
  `CURSOR_CONFIG_DIR`/`CURSOR_DATA_DIR` pointed at temp dirs, live `~/.cursor` files
  checked unchanged by checksum; script `/tmp/acp-spike/client3.py`):
  - The CLI has two picker modes (bundle `7206.index.js`, `cursor-acp-agent.ts`):
    `getModelPickerMode()` returns `"parameterized"` only if
    `clientCapabilities._meta.parameterizedModelPicker === true`, else `"variants"`.
  - Variants mode (what hmux and the earlier spike send): `model` values are variant
    strings, one per model, from the server's default (`isDefaultNonMaxConfig`):
    `"composer-2.5[fast=true]"`, `"grok-4.7[context=256k,reasoning_effort=high,fast=true]"`,
    `"claude-opus-5-5[context=300k,effort=medium,fast=false]"`. `composer-2.5[fast=false]`
    is not in the list, so it is "Invalid model value" (re-confirmed even after the
    config said fast=false).
  - Parameterized mode: `initialize` with
    `"clientCapabilities": {"fs": {...}, "terminal": false, "_meta": {"parameterizedModelPicker": true}}`.
    `session/new` returns plain ids and per-model parameter options:
    ```json
    {"id":"model","category":"model","currentValue":"composer-2.5",
     "options":[..., {"value":"composer-2.5","name":"Composer 2.5"}, ...]}   // 56 values
    {"id":"fast","name":"Fast","category":"model_config","currentValue":"true",
     "options":[{"value":"false","name":"Off"},{"value":"true","name":"Fast"}]}
    ```
    Parameters named thinking/reasoning/effort get `category: "thought_level"`; others
    get `"model_config"` (ACP RFD https://agentclientprotocol.com/rfds/model-config-category).
  - Selecting standard: `session/set_config_option {configId:"model", value:"composer-2.5"}`
    then `{configId:"fast", value:"false"}`. Both returned OK and `fast` `currentValue`
    became `"false"`. `session/set_model` is an alias for the `model` config option.
    The `--model` launch flag and bracket ids do not get you non-Fast (forum reports below).
  - Persistence: the CLI writes the pick to `<config dir>/cli-config.json`
    (`selectedModel {"modelId":"composer-2.5","parameters":[{"id":"fast","value":"false"}]}`,
    `modelParameters["composer-2.5"]`). A new process then starts at `fast=false`.
    With the default config dir that is the owner's shared `~/.cursor/cli-config.json`,
    also read by Zed and the TUI. **So hmux must launch with its own
    `CURSOR_CONFIG_DIR`** (e.g. under hmux app data). Verified: a fresh empty config
    dir still authenticates (token is in the keychain, not this file), starts at
    `model=default`, and accepts `composer-2.5` + `fast=false`. Env vars found in the
    bundle: `CURSOR_CONFIG_DIR` (else `$XDG_CONFIG_HOME/cursor`, else `~/.cursor`),
    `CURSOR_DATA_DIR`. Neither is in public docs (**UNVERIFIED as a stable contract**).
  - Owner's live config (model keys only): `selectedModel {modelId:"composer-2.5",
    parameters:[{id:"fast",value:"true"}]}`, `modelParameters["composer-2.5"] = [{id:"fast",value:"true"}]`.
    So Fast is a per-config-dir saved default for a request parameter, not an account
    setting. Note: the earlier spike's `set_config_option` ran against the live
    `~/.cursor` (it set the value already there).
  - Zed: issue https://github.com/zed-industries/zed/issues/57571 (Zed 1.3.x did not
    send the flag, so Composer was Fast-only; workaround was a proxy injecting it). Closed
    2026-06-23 via PR #59694; confirmed in Zed 1.8.2-pre ("Fast/Off toggle for
    Composer 2.5"). That is why the owner's Zed shows one plain "Composer 2.5".
  - **Caveat, UNVERIFIED:** that the backend honours `fast=false`. Reports:
    https://forum.cursor.com/t/document-and-stabilize-non-fast-model-selection-for-acp-stdio-sessions/165622
    (Jul to Sep 2026: launch with non-fast ids still logged `providerOptions.cursor.modelName
    = composer-2.5-fast`; set_config_option "acknowledged ... but did not reliably change
    the runtime model"; no staff fix) and
    https://forum.cursor.com/t/cursor-cli-acp-reports-grok-4-6-fast-despite-explicitly-selecting-the-listed-non-fast-model/174835
    (Oct 2026, CLI 2026.10.14: staff: "your `fast=false` gets silently replaced with the
    default" and "the requests are actually being sent to the Fast variant"; staff's
    workaround is the same `parameterizedModelPicker` flag, after which fast stayed false).
    Verify with one short prompt: check session storage under the data dir for the
    runtime model name and the Cursor/Grok usage dashboard row (standard vs Fast).
- Grok Build `grok agent stdio` (now 1.0.100): still lists only grok-4.7/4.6/4.5 variants,
  no Composer, so it is not a path to Composer.
- Grok Build (`grok agent stdio`, grok 1.0.97): `authMethods` `cached_token`,
  `grok.com`; config options `model` (grok-4.7, grok-4.7-build-fast, grok-4.6,
  grok-4.5) and `reasoning_effort` (category `thought_level`). Composer is **not**
  in this install's list. Dummy MCP got `initialize`, `initialized`, `tools/list`.
  Headless auth: `XAI_API_KEY` or `grok login`; `authenticate` with
  `_meta: {headless: true}`. https://docs.grok.com/build/cli/headless-scripting.md
- Cursor ACP docs: ACP supports MCP; **team-level MCP servers configured in the Cursor
  dashboard are not supported in ACP mode**; an unanswered permission request blocks
  the tool call (via search summary of cursor.com/docs/cli/acp; the page now
  redirects, so **UNVERIFIED first-hand**). The JetBrains "client MCP not passed
  through" forum report is contradicted by the local test for client-supplied
  servers.
- Zed listing: install via the Cursor app, `agent acp`, "MCP server support",
  "Permission-based tool approval". https://zed.dev/acp/agent/cursor
- Rebrand: https://docs.grok.com/build/whats-new ("combines ... the Grok CLI and the
  Cursor CLI"; legacy Cursor CLI = `agent`; `cursor-agent update --channel grok`).
  Date 2026-11-30 from third-party posts, e.g.
  https://enjoy.dev/blog/cursor-is-now-grok-build/ (**UNVERIFIED** first-party).
- Billing: https://docs.grok.com/build/agents-window/models-and-pricing. Composer 2.5
  standard $0.50 in / $0.20 cache read / $2.50 out; Fast $3 / $0.50 / $15 per M,
  priced as separate rows, so billed per request by the variant actually run. On Plus,
  Composer runs at fixed settings with "Fast is off"; Premium and up can "choose Fast
  mode and effort levels" (so the owner's account, which offers the toggle, is above
  Plus: **UNVERIFIED**). The page doesn't say Fast is the default; on this account the
  CLI server default variant for Composer is `fast=true`. Cursor CLI changelog notes
  Composer 2.5 subagents now "run and are billed at standard speed instead of the fast
  tier" (via search summary; cursor.com/docs/cli/changelog now 308s to docs.grok.com,
  so **UNVERIFIED first-hand**).
  Paid plans include a weekly pool for Grok + Composer; beyond it, prepaid credit at
  those rates. "Plus doesn't allow your own API keys." The page doesn't mention ACP;
  that CLI/ACP draws from the same pool is **UNVERIFIED** (it says the TUI does).
- ToS: no clause found that covers ACP or third-party clients. Cursor staff (forum,
  informal) say official clients are within terms and unofficial endpoint proxies
  break §1.5. A user paraphrases the AUP (2026-08-11) as banning "automated or
  non-human means". **UNVERIFIED**; get written confirmation before relying on it.
  https://forum.cursor.com/t/api-sdk-terms-of-use-question/159741,
  https://forum.cursor.com/t/does-using-oh-my-pi-s-cursor-provider-or-an-openai-compatible-proxy-to-the-same-endpoints-violate-cursor-s-tos/167778,
  https://cursor.com/terms-of-service

### 4. Other ACP agents (registry: https://agentclientprotocol.com/get-started/agents)

Spec requires stdio MCP for all agents; "verified" means tested on this machine.

| Agent | ACP launch | MCP via `session/new` | Model select | Notes |
|---|---|---|---|---|
| Cursor (legacy CLI) | `cursor-agent acp` | Verified (server spawned) | config option `model` (+ `fast` etc. with `parameterizedModelPicker`) | Standard Composer selectable with the opt-in; billing UNVERIFIED |
| Grok Build | `grok agent stdio` | Verified (`tools/list` seen) | `model` + `thought_level` | Composer not listed in this install |
| Codex CLI | `codex-acp` adapter | Spec-required; UNVERIFIED | UNVERIFIED | not installed |
| Gemini CLI | `gemini --acp` | Spec-required; UNVERIFIED | UNVERIFIED | not installed |
| OpenCode | `opencode acp` | Spec-required; UNVERIFIED | UNVERIFIED | not installed; any provider incl. local |
| Kimi CLI | `kimi acp` | Spec-required; UNVERIFIED | UNVERIFIED | not installed |
| Qwen Code | guide only | UNVERIFIED | UNVERIFIED | not installed |
| GitHub Copilot CLI | `copilot --acp --stdio` (preview) | UNVERIFIED | UNVERIFIED | not installed |

## Required code changes (for a per-ticket worker agent kind)

1. `src-tauri/src/acp_runtime/launch.rs`: `AgentKindSpec { program, args, env, installed_check }`;
   keep Claude path; add Cursor (`cursor-agent acp`) / Grok (`grok agent stdio`) found on login PATH.
   For Cursor set `CURSOR_CONFIG_DIR` (and probably `CURSOR_DATA_DIR`) to an hmux-owned dir so model
   picks don't rewrite the owner's `~/.cursor/cli-config.json` used by Zed.
   `mod.rs:~1486` `initialize`: add `clientCapabilities._meta.parameterizedModelPicker: true` (for Cursor;
   harmless to others). `apply_next`/StartPicks: support a generic `(configId, value)` pick so a
   `category: "model_config"` option like `fast=false` can be set after `model`.
2. `src-tauri/src/acp_runtime/app.rs` (~line 261): pass per-tab kind into `adapter_spec`.
3. Store: persist worker kind on the agent's `acp` info (store model in `hmux_core`), so restarts relaunch the right binary.
4. `src-tauri/src/tickets/config.rs`: `worker_agent: Claude | Cursor | Grok | Custom{cmd,args}`,
   `worker_model: Option<String>` (adapter-native id); per-kind mode mapping
   (`PermissionMode` → Cursor `agent`, etc.); disable advisor and subagents/teams when kind ≠ Claude.
5. `src-tauri/src/tickets/host.rs` `create_ticket_tab`: set kind and kind-appropriate StartPicks.
6. `src-tauri/src/acp_runtime/subagents.rs` `session_meta`: send `claudeCode` meta only to Claude.
7. `src-tauri/src/acp_runtime/mod.rs`: treat a missing `thought_level` as a skip (check
   `apply_next`); per-kind `NotLoggedIn` message; `ClaudeNotInstalled` → generic `AgentNotInstalled`.
8. `src-tauri/src/acp_runtime/blocks.rs`: fallback tool naming from ACP `kind`/`title`.
9. `src-tauri/src/acp_runtime/auth.rs`: per-kind status/login command, or "run X login in a terminal".
10. UI: `ui/src/app/board/board-settings.component.ts` (worker kind + model from adapter list),
    `model.ts`/`effort.ts`/`model-picker` (adapter-reported lists), `usage*.ts` (hide for non-Claude), `status.ts`.
11. Reviewer (T-49, `src-tauri/src/tickets/review.rs`): no change; stays Claude. Make sure the send-back
    path re-prompts the worker tab whatever its kind (it uses `queue_prompt`, which is agent-neutral).

## Spike plan (no product code merged)

Goal: prove a non-Claude ACP agent, given hmux's real `hmux-hook mcp`, calls
`ticket_submit_for_review` and the board moves to Review.

Stage A, standalone (already partly done, safe, app not touched):
1. Scripts in `/tmp/acp-spike` (`client.py`, `dummy_mcp.py`) as run on 2026-12-04.
2. Extend `client.py`: after `session/new`, `session/set_config_option model=composer-2.5[fast=true]`,
   then `session/prompt`: "Call the tool ticket_submit_for_review with summary 'spike ok'. Do nothing else."
   Answer any `session/request_permission` with the first `allow_once` option.
3. Log: every JSON-RPC method, `session/update` kinds, the permission request, `dummy_mcp` `tools/list` +
   `tools/call` args, and the `session/prompt` `stopReason` and usage if reported.
4. Pass: `CALL {"name":"ticket_submit_for_review","arguments":{"summary":"spike ok"}}` appears in `mcp.log`,
   and the prompt ends `end_turn`. Fail: no `tools/list`, tool not called, or call blocked by a permission request
   that has no allow option. Cost: one short prompt on the owner's Cursor plan. **Needs owner OK** (not run).

Stage B, real hmux in a Dev/QA build (owner runs; do not use prod, do not run `scripts/e2e-phase1.sh`):
1. Wrapper `/tmp/acp-spike/cursor-acp.sh`: `exec cursor-agent acp "$@"` (the override takes no args).
2. Start a Dev build with `HMUX_ACP_ADAPTER=/tmp/acp-spike/cursor-acp.sh` (`launch.rs:19`, honoured in non-Prod only).
   Note: `adapter_spec` still requires a `claude` on PATH (`launch.rs:130`); fine on this machine.
3. Board: one trivial ticket (e.g. "add a line to README"), permission mode Default, model unset, checks trivial.
4. Watch the eventlog for `session/set_mode` error (expected: `default` is not a Cursor mode), tool cards, and the
   ticket run events.
5. Pass: ticket reaches Review with a non-empty summary via `ticket_submit_for_review`, and the T-49 reviewer
   (Opus 5.5) reviews it; a send-back reaches the Cursor tab and it resubmits. Fail: any of those steps missing.
   Record tokens and plan usage from the Cursor dashboard before and after.

## Cost model

Prices (per M tokens): Opus 5.5 $4 in / $0.20 cache read / $20 out; Sonnet 5.5 $2 / $0.10 / $10;
Haiku 5.5 $0.10 / $0.50 out (Anthropic API rates, claude-api skill table cached 2026-11-03).
Composer 2.5 standard $0.50 / $0.20 / $2.50, Fast $3 / $0.50 / $15 (docs.grok.com, above).
Standard Composer is 1/4 of Sonnet 5.5 and 1/8 of Opus 5.5 per input/output token
(cache reads: $0.20 vs Sonnet $0.10, so cache-heavy turns narrow the gap). Reachable
over ACP only with the `parameterizedModelPicker` opt-in plus `fast=false`; whether the
backend bills standard is **UNVERIFIED** (one-prompt check needed).

Shape (qualitative, no measured hmux numbers exist yet):
- Worker: dominant spend. Reads many files, many tool turns, re-sends growing context each
  turn (cache reads dominate input), writes code. Plus check/fix loops.
- Reviewer (T-49): reads ticket + summary + checks + diff vs base, may run tests read-only.
  Typically much smaller than the worker run (ESTIMATE: diff-sized, not repo-sized), but it is
  an agent tab, not one-shot, so it can explore.
- Per round: worker(round n) + reviewer(round n). Cap `reviewer_max_rounds` = 3 (default).

Where the saving disappears:
1. **Fast vs standard**: Fast Composer is 1.5x Sonnet 5.5 per token and saves nothing. The
   saving needs standard Composer, which needs hmux to send the opt-in, set `fast=false`,
   and use its own `CURSOR_CONFIG_DIR`. If Cursor silently falls back to Fast (reported
   bug), the saving disappears without any error. Check the dashboard per run in the spike.
2. Send-backs: each extra round adds a worker run plus a reviewer run. If a cheap worker needs one
   more round than a Sonnet worker on average, savings shrink fast (ESTIMATE; measure).
3. Lost cache: switching vendors means no shared cache; reviewer starts cold each round.
4. Subscription vs API: if the owner's Claude use is on a Claude subscription (hmux reads
   `claude auth status` with `authMethod: claude.ai`, `auth.rs`), the saving is plan headroom,
   not dollars. Same for Cursor/Grok pools. Then the question is "which plan runs out first".
5. Escalation: advisor-style escalation inside Cursor bills Cursor's Opus, not hmux's.

Measure before building: run the same 5-10 tickets on (a) Opus worker, (b) Sonnet 5.5 worker + Opus
reviewer (works today), (c) Composer Fast worker + Opus reviewer (Stage B build). Record tokens,
rounds, pass rate, wall time.

## Risks

- **Quality gap**: a cheap worker produces more send-backs; the reviewer may pass subtle bugs it
  cannot see from a diff. Keep checks mandatory and `reviewer_auto_merge` off at first.
- **Loops and cost caps**: T-49 caps rounds (3) and raised tickets (3). A non-Claude worker ignores
  `disallowedTools`, so it may spawn its own subagents (Cursor advertises a `create-subagent` skill and a
  "parallel Task reviewers" command; Grok has `--no-subagents`) unseen by hmux
  caps. Run with `--max-turns` style limits if the agent exposes them (Grok has `--max-turns`), plus
  hmux-side wall-time stop. No hmux view of the worker's spend: neither agent reports usage over
  ACP in the test (UNVERIFIED for prompt responses).
- **Security**: a third-party agent with auto-approve in a worktree can run any shell command, with
  the owner's user rights, network, and credentials (git, ssh, cloud CLIs). hmux's permission cards
  only work if the agent asks; bypass equivalents (`--force`/`--yolo`, Grok `bypassPermissions`)
  remove that. Recommend Default mode with hmux answering permissions, or a sandboxed profile
  (Grok `--sandbox`). The hmux MCP token is passed in env to the agent's MCP child, same as today.
- **Data to another vendor**: the whole worktree content the worker reads, prompts, and tool output
  go to Cursor/xAI and their model sub-processors (Cursor routes to OpenAI/Google/Anthropic/etc.
  depending on model). Check privacy mode / data-retention settings on the Cursor/Grok account.
- **Vendor churn**: Cursor → Grok Build rebrand in progress; `agent` binary already repointed to
  Grok on this machine. Pin by full path and version; expect ACP surface changes.
- **ToS**: unclear for driving the CLI from a third-party app on a subscription; see Evidence 3.

## Open questions for the owner

1. How do you pay today: Claude subscription (plan limits) or API (per token)? Same for Cursor/Grok
   (which plan; Plus has no BYOK)? The answer decides whether this saves money at all.
2. Standard Composer ($0.50/$2.50) is selectable over ACP with the `parameterizedModelPicker`
   opt-in (verified, no prompt). OK to spend one short prompt (isolated `CURSOR_CONFIG_DIR`, so
   Zed's default stays Fast) to confirm it really runs and bills as standard?
3. Try the no-code option first: Sonnet 5.5 (or Haiku 5.5) worker + T-49 Opus reviewer for a week?
4. OK to spend one short Cursor prompt for Spike Stage A, and to run a Dev build for Stage B?
5. Which vendors may see repo contents (Cursor/xAI, and their routed providers)?
6. Permission policy for non-Claude workers: Default (hmux prompts) only, or allow auto-approve?
7. Should we also target Grok Build (`grok agent stdio`) instead of the legacy `cursor-agent`,
   given the rebrand?
