#!/usr/bin/env bash
# Verify that each deployed contract instance's on-chain wasm hash matches the
# hash recorded in deployments/<network>.json and, where applicable, the
# release hashes in interface/wasm/SHA256SUMS.
#
# Usage: scripts/verify-deployment.sh <network>
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <network>" >&2
  exit 2
fi

NETWORK="$1"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEPLOY_FILE="$REPO_ROOT/deployments/${NETWORK}.json"
SUMS_FILE="$REPO_ROOT/interface/wasm/SHA256SUMS"

if [[ ! -f "$DEPLOY_FILE" ]]; then
  echo "ERROR: deployment file not found: $DEPLOY_FILE" >&2
  exit 2
fi

if ! command -v stellar >/dev/null 2>&1; then
  echo "ERROR: 'stellar' CLI not found in PATH" >&2
  exit 2
fi

if ! command -v jq >/dev/null 2>&1; then
  echo "ERROR: 'jq' not found in PATH" >&2
  exit 2
fi

# Load release hashes from interface/wasm/SHA256SUMS into an associative array
# keyed by contract name (e.g. "vault" -> "<sha256>").
declare -A RELEASE_HASHES=()
if [[ -f "$SUMS_FILE" ]]; then
  while read -r hash name; do
    [[ -z "${hash:-}" || "$hash" == \#* ]] && continue
    # Strip any leading path and .wasm suffix from the filename.
    base="$(basename "$name")"
    base="${base%.wasm}"
    RELEASE_HASHES["$base"]="$hash"
  done < "$SUMS_FILE"
fi

mismatches=0
checked=0

while IFS=$'\t' read -r contract id recorded_hash; do
  [[ -z "$contract" ]] && continue
  checked=$((checked + 1))

  # Fetch the on-chain wasm for the instance and hash it.
  onchain_hash=""
  if ! onchain_hash="$(stellar contract fetch --id "$id" --network "$NETWORK" 2>/dev/null | sha256sum | awk '{print $1}')"; then
    echo "MISMATCH [$contract] $id: failed to fetch on-chain wasm"
    mismatches=$((mismatches + 1))
    continue
  fi

  status="OK"
  if [[ "$onchain_hash" != "$recorded_hash" ]]; then
    status="MISMATCH"
    mismatches=$((mismatches + 1))
  fi

  release_hash="${RELEASE_HASHES[$contract]:-}"
  release_note=""
  if [[ -n "$release_hash" ]]; then
    if [[ "$onchain_hash" != "$release_hash" ]]; then
      status="MISMATCH"
      mismatches=$((mismatches + 1))
      release_note=" (release hash $release_hash differs)"
    else
      release_note=" (matches release hash)"
    fi
  fi

  echo "$status [$contract] $id: on-chain=$onchain_hash recorded=$recorded_hash$release_note"
done < <(jq -r '.contracts[] | [.contract, .id, .wasm_hash] | @tsv' "$DEPLOY_FILE")

if [[ $checked -eq 0 ]]; then
  echo "ERROR: no contracts found in $DEPLOY_FILE" >&2
  exit 2
fi

if [[ $mismatches -gt 0 ]]; then
  echo "FAILED: $mismatches mismatch(es) across $checked contract(s) on $NETWORK" >&2
  exit 1
fi

echo "OK: all $checked contract(s) on $NETWORK match recorded hashes"
