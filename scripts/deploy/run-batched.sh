#!/usr/bin/env bash
# Run a hardhat deploy script on many networks, BATCH_SIZE networks at a time.
# Each network is independent (own nonce), so a batch runs in parallel.
# Compiles once up front; each run uses --no-compile to avoid artifact races.
# Optionally verifies a fixed-address contract after each deploy.
#
# Usage:
#   BATCH_SIZE=5 VERIFY_ADDRESS=0x... scripts/deploy/run-batched.sh <script.ts> <network> [network...]
# Logs: $LOG_DIR/<network>.deploy.log and <network>.verify.log (default: ./batch-logs)
set -uo pipefail

SCRIPT="${1:?usage: run-batched.sh <script.ts> <network> [network...]}"
shift
[[ $# -gt 0 ]] || { echo "no networks given" >&2; exit 1; }
BATCH_SIZE="${BATCH_SIZE:-5}"
LOG_DIR="${LOG_DIR:-./batch-logs}"
VERIFY_ADDRESS="${VERIFY_ADDRESS:-}"
mkdir -p "$LOG_DIR"

npx hardhat compile >/dev/null || { echo "compile failed" >&2; exit 1; }

run_one() {
  local net="$1" deploy_status verify_status="skipped"
  if timeout 600 npx hardhat run --no-compile "$SCRIPT" --network "$net" \
      >"$LOG_DIR/$net.deploy.log" 2>&1; then
    deploy_status="ok"
  else
    deploy_status="exit=$?"
  fi
  if [[ -n "$VERIFY_ADDRESS" ]]; then
    if timeout 300 npx hardhat verify --network "$net" "$VERIFY_ADDRESS" \
        >"$LOG_DIR/$net.verify.log" 2>&1; then
      verify_status="ok"
    elif grep -qiE "already (been )?verified" "$LOG_DIR/$net.verify.log"; then
      verify_status="already-verified"
    else
      verify_status="failed (see $net.verify.log)"
    fi
  fi
  echo "$net | deploy=$deploy_status | verify=$verify_status"
}

nets=("$@")
for ((i = 0; i < ${#nets[@]}; i += BATCH_SIZE)); do
  batch=("${nets[@]:i:BATCH_SIZE}")
  echo "== batch $((i / BATCH_SIZE + 1)): ${batch[*]}"
  for net in "${batch[@]}"; do run_one "$net" & done
  wait
done
