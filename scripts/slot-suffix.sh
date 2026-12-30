#!/bin/sh
# What a full run adds to the name of its build folder or volume, so runs that
# go at the same time never share one: `-2` in slot 2, and so on. Nothing in
# slot 1 or outside the full-run queue, which keep today's names.
case ${HMUX_FULL_RUN_SLOT:-} in
  [2-8]) printf -- '-%s' "$HMUX_FULL_RUN_SLOT" ;;
esac
