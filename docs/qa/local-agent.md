# Local: checks in the real app

Status: **not run**. Ticket T-9 forbids opening apps. Automated tests and headless screenshots of the mock UI (dark, light, 700px wide) passed.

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
