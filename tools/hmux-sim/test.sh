#!/usr/bin/env bash
# Tests hmux-sim without a simulator. live_test.py is the part that needs one.
set -euo pipefail
cd "$(dirname "$0")"
./build.sh
for t in wire keys; do
  clang -fobjc-arc -Wall -Werror -framework Foundation "${t}_test.m" "$t.m" -o ".build/${t}_test"
  ".build/${t}_test"
done
.build/hmux-sim check
echo ok
