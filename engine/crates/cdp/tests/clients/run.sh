#!/bin/sh
# Builds the fake server, starts it, and drives it with real playwright-core and puppeteer-core.
#   ./x cdp sh 'sh crates/cdp/tests/clients/run.sh'
set -eu
NM=${ANVIL_NODE_MODULES:-$(cd ../node/node_modules && pwd)}
export ANVIL_NODE_MODULES=$NM NODE_PATH=$NM
cargo build -q -p anvil-cdp --example fake_server
BIN=$CARGO_TARGET_DIR/debug/examples/fake_server
LOG=$(mktemp); $BIN 0 > "$LOG" 2>"$LOG.err" & PID=$!
trap 'kill $PID 2>/dev/null || true' EXIT
for i in $(seq 1 100); do grep -q READY "$LOG" && break; sleep 0.1; done
URL=$(awk '/READY/{print $2}' "$LOG")
echo "server at $URL"
rc=0
for c in ${CLIENTS:-playwright puppeteer}; do
  timeout 90 node crates/cdp/tests/clients/$c.js "$URL" || rc=1
done
LOG2=$(mktemp); $BIN 0 s3cret-tok > "$LOG2" 2>"$LOG2.err" & PID2=$!
trap 'kill $PID $PID2 2>/dev/null || true' EXIT
for i in $(seq 1 100); do grep -q READY "$LOG2" && break; sleep 0.1; done
timeout 90 node crates/cdp/tests/clients/token.js "$(awk '/READY/{print $2}' "$LOG2")" s3cret-tok || rc=1
echo "--- server stderr"; head -n "${ERRLINES:-40}" "$LOG.err"
exit $rc
