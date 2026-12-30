#!/bin/sh
# The build jobs and nice level scripts/ticket-checks.sh runs at on this
# machine now. The first line is `<jobs> <nice>`, then what was chosen and a
# note for every setting that was not used. Changes nothing; always exits 0.
#
# Each HMUX_CHECKS_* setting is the environment variable when not empty, else
# its line in ~/.config/hmux/machine.conf, else the default here. The file is
# read, never run. See docs/machine-settings.md.
#
# $HMUX_MACHINE_CONF names another file; $HMUX_CHECKS_NOW (HH:MM) is for tests.
set -u

conf=${HMUX_MACHINE_CONF:-$HOME/.config/hmux/machine.conf}
notes=

note() {
  notes="$notes== $1
"
}

# Sets `value` to the setting $1, or to nothing.
setting() {
  eval "value=\${$1:-}"
  if [ -z "$value" ] && [ -f "$conf" ] && [ -r "$conf" ]; then
    # `KEY=value` lines; spaces around both are ignored; the last one wins.
    value=$(awk -v key="$1" '
      function trim(s) { gsub(/^[ \t\r]+|[ \t\r]+$/, "", s); return s }
      { at = index($0, "=") }
      at && trim(substr($0, 1, at - 1)) == key { found = trim(substr($0, at + 1)) }
      END { printf "%s", found }
    ' "$conf")
  fi
}

# Sets `value` to the number $1 between $3 and $4, or to the default $2.
number() {
  setting "$1"
  given=$value
  value=$2
  [ -n "$given" ] || return 0
  case $given in
    *[!0-9]* | ????*) note "$1=$given is not valid: using $2" ;;
    *)
      n=$given
      while [ "${n#0}" != "$n" ] && [ "${#n}" -gt 1 ]; do n=${n#0}; done
      if [ "$n" -ge "$3" ] && [ "$n" -le "$4" ]; then
        value=$n
      else
        note "$1=$given is not valid: using $2"
      fi
      ;;
  esac
}

# Sets `value` to the minute of the day of HH:MM in $1, or fails.
minutes() {
  case $1 in
    [01][0-9]:[0-5][0-9] | 2[0-3]:[0-5][0-9]) ;;
    *) return 1 ;;
  esac
  hour=${1%:*}
  minute=${1#*:}
  # Without the leading zero: sh reads 08 as a bad octal number.
  value=$((${hour#0} * 60 + ${minute#0}))
}

# Sets `value` to the minute of the setting $1, or to nothing.
clock() {
  setting "$1"
  given=$value
  value=
  [ -z "$given" ] || minutes "$given" || {
    value=
    note "$1=$given is not valid: using no time"
  }
}

number HMUX_CHECKS_DAY_JOBS 4 1 64
day_jobs=$value
number HMUX_CHECKS_DAY_NICE 15 0 19
day_nice=$value
# 6: the fewest jobs within 10% of the fastest cold test build on a 12-core Mac
# (docs/qa/2026-12-30-t46-timings.md).
number HMUX_CHECKS_NIGHT_JOBS 6 1 64
night_jobs=$value
number HMUX_CHECKS_NIGHT_NICE 5 0 19
night_nice=$value

setting HMUX_CHECKS_NIGHT_START
from=$value
setting HMUX_CHECKS_NIGHT_END
to=$value
night=
if [ -n "$from$to" ]; then
  clock HMUX_CHECKS_NIGHT_START
  start=$value
  clock HMUX_CHECKS_NIGHT_END
  end=$value
  if [ -z "$start" ] || [ -z "$end" ] || [ "$start" -eq "$end" ]; then
    note 'no night window: it needs a start and an end that differ'
  elif minutes "${HMUX_CHECKS_NOW:-$(date +%H:%M)}"; then
    now=$value
    if [ "$start" -lt "$end" ]; then
      [ "$now" -ge "$start" ] && [ "$now" -lt "$end" ] && night=1
    else
      { [ "$now" -ge "$start" ] || [ "$now" -lt "$end" ]; } && night=1
    fi
  fi
fi

if [ -n "$night" ]; then
  printf '%s %s\n== limits: night (%s to %s), %s build jobs, nice %s\n' \
    "$night_jobs" "$night_nice" "$from" "$to" "$night_jobs" "$night_nice"
else
  printf '%s %s\n== limits: day, %s build jobs, nice %s\n' \
    "$day_jobs" "$day_nice" "$day_jobs" "$day_nice"
fi
printf '%s' "$notes"
