# Local: checks in the real app

Status: run on 2026-12-29 (owner approved) except the parts marked **not run** below. QA build driven with `hmux qa`, throwaway data folder and tmux socket; Ollama 0.40.26, `gemma4:26b-a4b-it-qat` at 32k context.

Needs: a QA build of branch `hmux/t-9-local-chat-privately-with-an-ollama-mode`, Ollama running with `gemma4:26b-a4b-it-qat`, OpenCode 2 or newer. Ollama's context slider at 64k or more.

1. Settings › Agents › Local: Add. Start a Local tab from the + menu and from ⌘K.
2. Turn Wi-Fi off. Send a message, then an image. Quit and reopen the app; send a follow-up in the same tab. Expect replies each time.
3. Turn Wi-Fi on. Ask: "run `curl https://example.com`", approve it. Expect it to fail to resolve or connect.
4. Quit Ollama mid-reply. Expect "Ollama isn't running"; Open Ollama, send again, it works.
5. Delete the tab's model in Ollama (only one you can download again). Expect "… is no longer in Ollama" and Choose a model.
6. Set Ollama's context to 32k, send a message, open Settings › Agents. Expect "Works, but Ollama's context is set low" and How to fix.
7. Change a tab's mode to Full access, send a message: it runs a command without asking. Change back.
8. Pick a text-only model (if installed) and send an image. Expect the refusal, with the draft kept.
9. In a Claude tab type `@`: the Local tab is not listed. In a remote project: Local is not offered.
10. Check a Claude, a Codex and a Grok tab still work.
11. With a saved Local chat, quit hmux, quit Ollama, reopen hmux. Expect "Not loaded", "Ollama isn't running" and Open Ollama; click it and the conversation loads by itself.

## Results

| Step | Result |
|---|---|
| 1 | Pass. Added in Settings; listed in + menu and ⌘K; tab started from ⌘K. |
| 2 | Pass. Wi-Fi off (`curl` outside failed): text reply, image reply, quit and reopen, follow-up in the same tab still knew the image. |
| 3 | Pass. `curl: (6) Could not resolve host`; the same curl outside returns 200. |
| 4 | Pass. Ollama's processes were killed mid-reply (it refused an AppleScript quit). |
| 5 | Pass, with a throwaway `ollama cp` alias instead of deleting a real model. Draft kept. |
| 6 | Pass at the Mac's own 32k setting. |
| 7 | Pass. |
| 8 | **Not run**: both installed models see images. Covered by tests. |
| 9 | `@` in a Claude tab lists Codex and Grok, not Local. **Remote project: not run** (no remote in the QA data). Covered by tests. |
| 10 | Pass: one short reply each from Claude, Codex and Grok. |
| 11 | Pass. |

"Local needs Ollama" / Get Ollama (Ollama not installed) was not run live; covered by tests.

## Seen along the way

- After a tab restarts (mode change), the `@pasted-….png` line of a sent image no longer shows in the history.
- Settings › Agents kept "Ollama isn't running" after Open Ollama until the window got focus again. Fixed after this run (it now looks until Ollama answers, up to ten times); not rechecked in the real app.
