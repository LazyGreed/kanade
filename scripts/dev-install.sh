#!/bin/sh
set -eu

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
dest="${KANADE_BIN:-${HOME}/.local/bin/kanade}"
tmp="${dest}.new.$$"

cargo build --locked --profile local --bin kanade --manifest-path "${repo_root}/Cargo.toml"

install -D -m 755 "${repo_root}/target/local/kanade" "${tmp}"
mv -f "${tmp}" "${dest}"

# Restart only the running --umbriel-shell child so the supervisor respawns the new binary.
pids=$(pgrep -f "^${dest} --umbriel-shell$" || true)
if [ -n "${pids}" ]; then
    # shellcheck disable=SC2086
    kill -TERM ${pids}
    sleep 1
    pgrep -af "^${dest} --umbriel-shell$" || true
fi
