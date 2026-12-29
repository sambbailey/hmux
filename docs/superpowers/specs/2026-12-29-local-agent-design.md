# Local: chat with a model that runs on this Mac

Status: the owner asked for a plan and a ticket, 2026-12-29. Plan: `docs/superpowers/plans/2026-12-29-local-agent.md`.

## Why

The owner wants private, offline chats with a local model in hmux. Later, as laptop models get better, local models should do ticket work while Opus 5.6 reviews it.

## What the owner decided

- Local works like Codex and Grok Build: an agent of its own on hmux's normal engine.
- OpenCode is the agent behind it, not Claude Code and not one hmux writes itself.
- Chat first. Local ticket workers later.

Everything below that isn't in this list is a proposal.

## Goals

- Start a Local tab from the places that start Codex or Grok Build, pick an installed Ollama model, and chat, with images.
- What you type in a Local tab stays on this Mac, and the tab works with Wi-Fi off.
- It always says plainly what is missing: OpenCode, Ollama, a model, or enough context.

## Not in this change

- Local models as ticket workers, subagents or teammates. That gets its own design (see "Later").
- Downloading or deleting models from hmux. Ollama does that.
- LM Studio, other model servers, and Ollama's cloud models.
- Remote workspaces. Local isn't offered there: "this Mac" would be wrong.

It has failed if a Local chat reaches the internet, or quietly answers from a cloud model.

## Step 0: try it before building

No hmux code until this passes. Run OpenCode with a model that fits, in a Terminal tab, on three small real tasks: a question about this repo, a one-file edit, and a question about a screenshot.

**The model.** The downloaded `qwen4:35b-a3b` is 36 GB, and this Mac has 36 GiB of memory for everything. It isn't expected to run usably, and Ollama lists no smaller Qwen4. Use one of about 20 GB or less with tools and vision. Ask the owner before downloading or running one. From Ollama's pages, 2026-12-29:

| Model | Size | Images | For this Mac |
| --- | --- | --- | --- |
| `gemma4:26b-a4b-it-qat` | 16 GB | yes | Try first: only part of it runs per word, so it should be the quicker of the big two |
| `qwen3.8:27b` | 18 GB | yes | Try second: all of it runs per word, so expect it to be slow |
| `qwen3:14b` | 9.3 GB | no | Fits easily, but older and text only |

**Context.** Ollama's docs ask for at least 64k tokens for coding tools, and give a Mac this size 32k by default. The setting is the context slider in the Ollama app. `ollama ps` shows what was given, and whether the model fits on the GPU.

**Record:** time to first reply, tokens per second, memory used, and whether each task was done.

**Stop** and go back to the owner if replies are too slow to use, or tools mostly fail.

In the same step, check over ACP, with a throwaway script:

1. A session lists the Ollama models, and a chosen one is used.
2. An image reaches the model.
3. Permission prompts, cancel, and resume after a restart.
4. The offline rules below hold.

## What you see

The owner picked from [the mock options](2026-12-29-local-agent-mocks.html) on 2026-12-29: the logo follows the model, with no "Local" tag and nothing added to the footer (option C without its chip). Settings and error screens are as drawn there.

- **Name:** "Local", with "On this Mac" under it in the + menu. OpenCode is named only in Settings.
- **Icon:** the logo of the model's maker (Qwen, Gemma, …), so it follows the model. The Ollama logo in menus and for unknown makers. Official SVGs, coloured like the Codex mark.
- **Tag:** none. The tab is told apart by its name and logo.
- **Model picker:** the installed Ollama models that can chat and use tools. One without vision refuses an image and says why.
- **Modes:** "Ask first" (default) asks before edits and commands. "Full access" doesn't, and Settings says that its commands can reach other apps on this Mac ([trial](../../qa/local-agent-trial.md), "Holes").
- **Usage meter:** Local isn't in it. There is no limit to show.

Settings › Agents gets a Local row and page, like the others, with a default model and mode. It has no sign-in. Its extra states:

| State | Line | Button |
| --- | --- | --- |
| OpenCode missing | Needs OpenCode | Install |
| Ollama missing | Needs Ollama | Get Ollama (opens its site) |
| Ollama not running | Ollama isn't running | Open Ollama |
| No usable model | No model yet. Get one in Ollama | Check again |
| Under 64k context | Works, but Ollama's context is set low | How to fix |

The last one doesn't block Local. The same reasons show in a tab that can't start.

## How it works

```
hmux chat → opencode acp → Ollama on this Mac → model
```

**Agent.** A new id, `local`, next to `claude`, `codex` and `grok`: in `AGENT_IDS`, the store, `spawn_acp_agent`, the launch code and the UI's `HARNESSES`. A new `acp_runtime/local.rs` follows `grok.rs`. It counts as not Claude, so the Claude-only features stay off. Unlike the others, it isn't added by itself at first start just because OpenCode is found: Local is added only by the owner.

**Install.** OpenCode's own installer (`https://opencode.ai/v2/install`, with `bash`) through the existing install runner. Read it, and run it in an empty home folder, before shipping, as was done for the other three.

**OpenCode's settings.** hmux gives its OpenCode a config and data folder of its own, so the owner's OpenCode setup and logins are neither used nor changed. It allows the Ollama provider only, turns off updates and sharing, and uses the chosen local model for side jobs such as titles too.

OpenCode v2 renamed several settings, and its docs don't confirm the provider allowlist. Settle the exact keys in step 0 against the installed version.

**Models.** hmux reads `/api/tags` and `/api/show` on `127.0.0.1:11434` for the list and for what each model can do. Cloud models are left out. The model is saved with the tab. If it's gone later, the tab says so and asks for another; it never swaps by itself.

**Messages while it replies.** OpenCode refuses a second prompt during a turn. hmux keeps it in the tab's own queue until the turn ends.

## Staying on this Mac

Settings alone aren't proof, since OpenCode also ships with hosted models. So there are two layers:

1. The settings above.
2. OpenCode runs under a macOS sandbox profile that blocks all network except this Mac itself. Commands it runs are blocked too, so `git push` and `npm install` don't work in a Local tab. For a private chat that is the point.

Apple marks the `sandbox-exec` tool as deprecated, though it still works. If step 0 shows it can't be used, go back to the owner rather than ship on settings alone.

Ollama is a separate app and isn't sandboxed; hmux only ever asks it for local models.

**Other agents.** `@`-ing a chat in a Claude tab hands Claude a copy of it, and lets Claude message it. That would send a private chat to Anthropic, so a Local tab can't be `@`-ed or asked. Local gets none of hmux's own tools in this version either, like Codex and Grok.

**iPhone alerts** pass through Apple. For a Local tab they say only "Local needs you", without the question.

## Approaches considered

1. **OpenCode over ACP (picked by the owner).** Built for any model, independent of Claude, the same shape as Codex and Grok Build. Costs one more install and its own settings to manage.
2. **Claude Code pointed at Ollama.** Least work, everything is already installed. But it is made for Claude, and sends long instructions that a laptop model reads slowly.
3. **hmux talks to Ollama directly.** The fastest chat, but no file access or tools unless hmux writes its own agent, as Zed did. Ticket work would start from zero.

## Later: local works, Opus 5.6 reviews

The board already has a separate reviewer model. What is missing is a choice of worker agent, and Local using hmux's ticket tools. Design it once a local model finishes a few small real tickets. The network block needs a fresh look then, because ticket work often needs `npm install`.

## Tests

- Rust: finding OpenCode, the launch command and its environment, the model filter (cloud, no tools, no vision), every missing state against a fake Ollama, and that Local isn't added by itself.
- A recorded OpenCode session as an ACP fixture: reply, permission, cancel, resume, image.
- UI: the + menu, ⌘K, settings states, icon by model, image refused without vision.
- By hand in the real app, with Wi-Fi off: a new chat, an image, a restart. Then with Wi-Fi on: a command that tries to reach the internet fails.
- By eye: dark and light, desktop and a narrow window.
- `DESIGN.md` gets a Local entry.

## Left to the builder

File layout, the sandbox profile's exact rules, how often the model list refreshes, and the error wording.

## Sources

Read 2026-12-29: [OpenCode over ACP](https://opencode.ai/docs/acp/), [its providers](https://opencode.ai/docs/providers/), [its config](https://opencode.ai/docs/config/), [Ollama context length](https://docs.ollama.com/context-length), [Qwen4 tags](https://ollama.com/library/qwen4/tags), [Zed external agents](https://zed.dev/docs/ai/external-agents).
