#!/bin/sh
# Run with kanade plugin run examples/plugins/focus.sh
pages=18
total=30
printf '{"version":1,"widget":{"id":"reading","seconds":30,"text":"Reading","value":"%d of %d pages","percent":%d}}\n' \
    "$pages" "$total" "$((100 * pages / total))"
