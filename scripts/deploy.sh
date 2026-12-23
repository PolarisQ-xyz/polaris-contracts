#!/usr/bin/env bash
# Deploy and initialize a Polaris contract on a given network.
#
# Usage: scripts/deploy.sh <network> <contract>
#
#   <network>   testnet | mainnet | futurenet | local
#   <contract>  market | perpetual | vault | smart-wallet-factory | mock-redstone | mock-lazer
#
# Built on the stellar CLI. For the factory this performs the full
# upload -> capture wasm hash -> initialize(admin, wasm_hash, origin)
# sequence. Results are appended to .contracts[] in deployments/<network>.json
# (schema: scripts/check-deployments.sh); the previous live entry for the same
# contract is marked with superseded_by.
#
# Mock contracts (mock-redstone, mock-lazer) are refused on any network
# other than testnet.
set -euo pipefail

NETWORK="${1:-}"
CONTRACT="${2:-}"

if [[ -z "$NETWORK" || -z "$CONTRACT" ]]; then
  echo "usage: $0 <network> <contract>" >&2
  echo "  networks:  testnet | mainnet | futurenet | local" >&2
  echo "  contracts: market | perpetual | vault | smart-wallet-factory | mock-redstone | mock-lazer" >&2
  exit 1
fi

# Check tools before any network call: a missing jq would otherwise only
# surface after the contract is deployed, before its address is recorded.
command -v stellar >/dev/null || { echo "error: 'stellar' CLI not found in PATH" >&2; exit 1; }
command -v jq >/dev/null || { echo "error: 'jq' not found in PATH" >&2; exit 1; }

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEPLOYMENTS_DIR="$REPO_ROOT/deployments"
DEPLOYMENTS_FILE="$DEPLOYMENTS_DIR/$NETWORK.json"

# Map network name to the stellar CLI network flag.
case "$NETWORK" in
  testnet)   CLI_NETWORK="testnet" ;;
  mainnet)   CLI_NETWORK="mainnet" ;;
  futurenet) CLI_NETWORK="futurenet" ;;
  local)     CLI_NETWORK="local" ;;
  *)
    echo "error: unknown network '$NETWORK'" >&2
    exit 1
    ;;
esac

# Refuse to deploy mock contracts anywhere but testnet.
case "$CONTRACT" in
  mock-redstone|mock-lazer)
    if [[ "$NETWORK" != "testnet" ]]; then
      echo "error: refusing to deploy mock contract '$CONTRACT' on '$NETWORK' (testnet only)" >&2
      exit 1
    fi
    ;;
esac

# Resolve the source identity (stellar CLI uses the configured identity).
SOURCE="${STELLAR_SOURCE:-default}"

# Where `just build-wasm` puts the release artifacts.
WASM_DIR="$REPO_ROOT/target/wasm32v1-none/release"

# Map contract name to its wasm artifact path, and to the name it is recorded
# under in deployments/<network>.json.
RECORD_NAME="$CONTRACT"
case "$CONTRACT" in
  market)        WASM="$WASM_DIR/polaris_market.wasm" ;;
  perpetual)     WASM="$WASM_DIR/polaris_perpetual.wasm" ;;
  vault)         WASM="$WASM_DIR/polaris_vault.wasm" ;;
  smart-wallet-factory)
    WASM="$WASM_DIR/polaris_smart_wallet_factory.wasm"
    RECORD_NAME="factory"
    ;;
  mock-redstone) WASM="$WASM_DIR/polaris_mock_redstone.wasm" ;;
  mock-lazer)    WASM="$WASM_DIR/polaris_mock_lazer.wasm" ;;
  *)
    echo "error: unknown contract '$CONTRACT'" >&2
    exit 1
    ;;
esac

if [[ ! -f "$WASM" ]]; then
  echo "error: wasm not found at $WASM (run 'just build-wasm' first)" >&2
  exit 1
fi

mkdir -p "$DEPLOYMENTS_DIR"

# Upload the wasm and capture its hash.
echo "uploading $CONTRACT wasm..."
WASM_HASH="$(stellar contract upload \
  --network "$CLI_NETWORK" \
  --source "$SOURCE" \
  --wasm "$WASM")"
echo "wasm hash: $WASM_HASH"

# Constructor arguments, where the contract takes any. mock-redstone's admin
# is the only account that may call its setters: it must be the account
# polaris-oracle signs `set_price` with.
CTOR_ARGS=()
if [[ "$CONTRACT" == "mock-redstone" ]]; then
  CTOR_ARGS=(-- --admin "${MOCK_REDSTONE_ADMIN:-$SOURCE}")
fi

# Deploy the contract instance.
echo "deploying $CONTRACT..."
CONTRACT_ID="$(stellar contract deploy \
  --network "$CLI_NETWORK" \
  --source "$SOURCE" \
  --wasm-hash "$WASM_HASH" \
  ${CTOR_ARGS[@]+"${CTOR_ARGS[@]}"})"
# Print the ID right away so it's never lost if a later step fails.
echo "contract id: $CONTRACT_ID"

# Initialize where required.
case "$CONTRACT" in
  smart-wallet-factory)
    ADMIN="${FACTORY_ADMIN:-$SOURCE}"
    ORIGIN="${FACTORY_ORIGIN:-}"
    if [[ -z "$ORIGIN" ]]; then
      echo "error: FACTORY_ORIGIN must be set to initialize the factory" >&2
      exit 1
    fi
    echo "initializing factory (admin=$ADMIN, origin=$ORIGIN)..."
    stellar contract invoke \
      --network "$CLI_NETWORK" \
      --source "$SOURCE" \
      --id "$CONTRACT_ID" \
      -- initialize \
      --admin "$ADMIN" \
      --wasm_hash "$WASM_HASH" \
      --origin "$ORIGIN"
    ;;
  market|perpetual|vault)
    echo "note: $CONTRACT deployed; run its initialize via polaris-oracle or manually"
    ;;
  mock-redstone|mock-lazer)
    echo "note: $CONTRACT deployed (mock, testnet only)"
    ;;
esac

# Record the result in deployments/<network>.json, creating it if needed.
if [[ ! -f "$DEPLOYMENTS_FILE" ]]; then
  jq -n --arg network "$NETWORK" \
    '{network: $network, generated_from: "deployments/\($network).json", contracts: []}' \
    > "$DEPLOYMENTS_FILE"
fi

TMP="$(mktemp)"
jq --arg name "$RECORD_NAME" --arg id "$CONTRACT_ID" --arg hash "$WASM_HASH" \
  --arg now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  '.contracts |= (
    map(if .contract == $name and .superseded_by == null then .superseded_by = $id else . end)
    + [{contract: $name, id: $id, wasm_hash: $hash, deployed_at: $now, superseded_by: null}]
  )' "$DEPLOYMENTS_FILE" > "$TMP"
# Overwrite in place: mv would carry over mktemp's 0600 permissions.
cat "$TMP" > "$DEPLOYMENTS_FILE"
rm -f "$TMP"

echo "wrote $DEPLOYMENTS_FILE"
