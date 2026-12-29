#!/usr/bin/env bash
# Builds hmux-sim into tools/hmux-sim/.build/hmux-sim.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p .build
flags=(-fobjc-arc -Wall -Werror -O2 -mmacosx-version-min=13.0 -framework Foundation -framework IOSurface -framework VideoToolbox -framework CoreMedia -framework CoreVideo -framework CoreImage -framework CoreGraphics -framework ImageIO)
clang "${flags[@]}" main.m sim.m video.m still.m wire.m keys.m -o .build/hmux-sim
