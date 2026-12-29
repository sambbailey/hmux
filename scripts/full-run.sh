#!/bin/sh
# Run a full test suite in the machine's one-at-a-time queue
# (`hmux full-run`). Without an hmux that has it (CI, a plain clone), the
# command just runs.
if command -v hmux >/dev/null 2>&1 && hmux full-run --supported >/dev/null 2>&1; then
  exec hmux full-run -- "$@"
fi
exec "$@"
