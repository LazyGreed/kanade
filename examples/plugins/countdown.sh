#!/bin/sh
# Run with sh examples/plugins/countdown.sh while Kanade is running.
set -eu
id=example.countdown.$$
plugin() {
    kanade activity plugin v1 "$@"
}

plugin widget show "$id" 15 Countdown '10 seconds' 0
trap 'plugin widget remove "$id" || :' EXIT
trap 'exit 1' HUP INT TERM
plugin island start "$id" Countdown
trap 'plugin island fail "$id" Interrupted || :; plugin widget remove "$id" || :' EXIT
remaining=10
while [ "$remaining" -gt 0 ]; do
    sleep 1
    remaining=$((remaining - 1))
    percent=$((100 - remaining * 10))
    plugin widget update "$id" 15 Countdown "$remaining s" "$percent"
    plugin island progress "$id" "$percent"
done
plugin island end "$id" 'Time is up'
trap 'plugin widget remove "$id" || :' EXIT
sleep 1
