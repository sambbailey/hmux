#!/bin/sh
# Mark every source file of the checkout in the current directory as just
# changed. Checkouts that share a cargo target dir give their crates the same
# artifact names, and cargo judges freshness by mtime, so without this a build
# made from another checkout can pass for this one's. Dependencies stay cached.
set -eu
git ls-files -z --cached --others --exclude-standard | xargs -0 touch -c
