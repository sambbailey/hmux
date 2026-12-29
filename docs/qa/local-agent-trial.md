# Local agent: trial of OpenCode with a local model

Run 2026-12-29 on an Apple silicon Mac with 36 GB of memory. Ollama 0.40.26, OpenCode 2.7.0, `gemma4:26b-a4b-it-qat`, **context 32,768** (Ollama's default for this Mac; the plan asked for 64k, not set during the trial).

## Verdict

- It works over ACP, offline sandbox included. Good enough for chat, slow for work in a repo.
- The sandbox stops the internet, **but a command can still reach services on this Mac**, and Ollama on this Mac can reach the internet. See "Holes".

## Install

`https://opencode.ai/v2/install`, read, then run with an empty `HOME`, no input and a bare `PATH`: 6 s. It wrote `.opencode/bin/opencode` (227 MB) and `opencode2` (a two-line shim), and added a `PATH` line to `.zshrc` (`--no-modify-path` stops that). On the real Mac it was run with `--no-modify-path`, which wrote `~/.opencode/bin`; the same session also left a short log and an empty `repos` folder in `~/.local/share/opencode`.

## Speed and memory

| | |
| --- | --- |
| Model load | 10 s |
| Ollama | 15 GB, 100% GPU |
| Generation | 42 tokens/s |
| Prompt reading | 170 tokens/s |
| First reply, cold | 46 s (OpenCode's own instructions are about 4.5k tokens) |
| Follow-up | 0.5 to 4 s |
| Mac while running | about 20% memory free, up to 13.5 GB swapped (other apps were open) |

## The three tasks

| Task | Time | Result |
| --- | --- | --- |
| "What happens to a message sent while the agent is replying?" about this repo | 106 s | Half right: said it is queued, named the UI file and missed `queue.rs` |
| Add a doc comment to a named function | 161 s | Done, one correct line (the text is shallow) |
| Question about a screenshot | 72 s | Right |

A fourth, badly posed task ("comment the first public function that has none"; there is none) looped for over 10 minutes with 20+ near-identical commands and never gave up. There is no step limit.

## ACP

| Check | Result |
| --- | --- |
| `initialize` | protocol 1; `loadSession`, images |
| Models | `configOptions` `model`, values `ollama/<name>`; set with `session/set_config_option`. It lists every Ollama model that completes, so hmux must filter |
| Modes | only `build` and `plan`. "Full access" has to come from the config |
| Reply, image | work |
| Permission | `session/request_permission`, options `once`, `always`, `reject` |
| Cancel | first turn ends `cancelled` at once |
| Resume in a new process | `session/load` replays the chat |
| Second prompt mid-turn | error `-32603` "Session already has an active ACP prompt" |
| Ollama gone mid-turn (simulated with a local proxy) | the turn fails with `-32603`, `errorName` `provider.transport`, **after about 80 s** of retries. Unanswered prompts stay in the history and get answered with the next one |
| Processes | `opencode acp` starts a private `opencode serve --stdio` child (own process group) which exits with it |

Recorded lines: `crates/hmux-runtime/tests/fixtures/acp/local_*.jsonl` (the image data is cut).

## Config

In a folder of hmux's own, given as `XDG_CONFIG_HOME` (with `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`):

```json
{
  "$schema": "https://opencode.ai/config.json",
  "model": "ollama/<model>",
  "update": "disable",
  "share": "disabled",
  "agents": { "title": { "model": "ollama/<model>" }, "compaction": { "model": "ollama/<model>" } },
  "policies": [
    { "action": "provider.use", "resource": "*", "effect": "deny" },
    { "action": "provider.use", "resource": "ollama", "effect": "allow" },
    { "action": "websearch.use", "resource": "*", "effect": "deny" }
  ],
  "permissions": [
    { "action": "edit", "resource": "*", "effect": "ask" },
    { "action": "shell", "resource": "*", "effect": "ask" },
    { "action": "execute", "resource": "*", "effect": "deny" },
    { "action": "webfetch", "resource": "*", "effect": "deny" },
    { "action": "websearch", "resource": "*", "effect": "deny" }
  ]
}
```

Full access: `"permissions": [{ "action": "*", "resource": "*", "effect": "allow" }]` (tested: a command ran unasked).

Environment: `OPENCODE_DISABLE_AUTOUPDATE`, `..._MODELS_FETCH`, `..._FREE_MODELS`, `..._PROJECT_CONFIG`, `..._CLAUDE_CODE`, all `1`.

For the build:

- OpenCode believes the context is 262,144, whatever Ollama loaded. Give it the real limit, or long chats are cut off silently.
- The `execute` deny (OpenCode's run-JavaScript tool) was added late; check it removes the tool.
- Its `question` tool fails over ACP; deny it too.
- It also probes `127.0.0.1:8000` for another local model server. The provider policy ignores what it finds.

## Sandbox

```scheme
(version 1)
(allow default)
(deny network*)
(allow network-bind network-inbound (local ip "localhost:*"))
(allow network-outbound (remote ip "localhost:*"))
(deny appleevent-send)
(deny lsopen)
(deny job-creation)
(deny mach-lookup (global-name "com.apple.nsurlsessiond"))
```

Chat works under it. From a shell inside it, these fail: `curl` by name and by address, DNS lookup, `ping`, `open`, AppleScript to another app, `launchctl submit`, and tmux's socket. The design's first profile also allowed unix sockets, which let a command drive tmux, and so run anything outside the sandbox; that is removed.

## Holes

A command in a Local tab can connect to anything listening on this Mac:

- **Ollama** (needed for chat). Its API can pull from and push to remote registries, and run cloud models if signed in, so a command can get data out through it. Cloud can be switched off in Ollama's settings; pull and push can't.
- hmux's own server, Docker's published ports, dev servers.

Blocking single ports in `sandbox-exec` did not work reliably (port 40000 could be blocked, 20000 and 47600 could not). "Ask first" shows each command before it runs; "Full access" does not. Closing this properly means a filtering proxy in front of Ollama and a way to keep the shell tool off localhost, which the sandbox alone can't give.

## Not run

- **Chat with Wi-Fi off.** Turn Wi-Fi off and send a message in a Local tab. (The sandbox already blocks everything beyond this Mac.)
- **64k context.** Ollama app, Settings, context length slider to 64k; then `ollama ps` should show 65536. Expect more memory use.
- **Ollama app actually quitting mid-turn** (simulated only).
