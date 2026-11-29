#!/bin/sh
# Fake Claude Code: fires the hook sequence of one prompt/permission/stop turn
# through the given hootty-hook binary, then idles like a waiting session.
# Usage: fake-claude.sh <hook_bin>
hook="$1"
printf '%s' '{"session_id":"s-1"}' | "$hook" SessionStart
printf '%s' '{"prompt":"hi"}' | "$hook" UserPromptSubmit
printf '%s' '{"tool_name":"Bash"}' | "$hook" PermissionRequest
printf '%s' '{}' | "$hook" PostToolUse
printf '%s' '{"last_assistant_message":"All tests pass\nmore"}' | "$hook" Stop
sleep 30
