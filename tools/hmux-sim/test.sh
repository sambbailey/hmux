#!/usr/bin/env bash
# Tests hmux-sim without a simulator. live_test.py is the part that needs one.
set -euo pipefail
cd "$(dirname "$0")"
./build.sh
for t in wire keys; do
  clang -fobjc-arc -Wall -Werror -framework Foundation "${t}_test.m" "$t.m" -o ".build/${t}_test"
  ".build/${t}_test"
done
clang -fobjc-arc -Wall -Werror -framework Foundation -framework IOSurface -framework CoreImage -framework CoreGraphics -framework ImageIO still_test.m still.m wire.m -o .build/still_test
.build/still_test
.build/hmux-sim check
echo ok
