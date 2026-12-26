#!/usr/bin/env bash
# Deploy and initialize a Polaris contract on a given network.
#
# Usage: scripts/deploy.sh <network> <contract>
#
#   <network>   testnet | mainnet | futurenet | local
#   <contract>  market | perpetual | vault | smart-wallet-factory | mock-redstone | mock-lazer
#
# Built on the stellar CLI. For the factory this uploads the factory wasm
# and the smart-wallet wasm it pins, then deploys the factory with
# constructor args (admin, wasm_hash, origin) in the same transaction. The
# vault is deployed with constructor args (admin, collateral) the same way;
# set VAULT_COLLATERAL (and optionally VAULT_ADMIN, default: the source).
# Results are appended to .contracts[] in deployments/<network>.json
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

# Confirm the RPC endpoint actually serves the network we were asked for,
# before anything is uploaded or written to deployments/<network>.json.
# Two ways this goes wrong without the check:
#   - The stellar CLI's built-in `mainnet` has no RPC URL (SDF runs no
#     public mainnet RPC), so a mainnet deploy fails with an opaque
#     "Invalid URL" error.
#   - STELLAR_RPC_URL + STELLAR_NETWORK_PASSPHRASE in the environment
#     silently override --network, so leftover testnet values would deploy
#     to testnet and record the result as mainnet.
# See docs/mainnet-rpc.md for which provider to use.
case "$NETWORK" in
  testnet)   EXPECTED_PASSPHRASE="Test SDF Network ; September 2015" ;;
  mainnet)   EXPECTED_PASSPHRASE="Public Global Stellar Network ; September 2015" ;;
  futurenet) EXPECTED_PASSPHRASE="Test SDF Future Network ; October 2022" ;;
  local)     EXPECTED_PASSPHRASE="Standalone Network ; February 2017" ;;
esac

if ! NETWORK_INFO="$(stellar network info --network "$CLI_NETWORK" --output json)"; then
  echo "error: could not query the RPC endpoint for '$NETWORK'" >&2
  if [[ "$NETWORK" == "mainnet" ]]; then
    echo "  SDF runs no public mainnet RPC. Set STELLAR_RPC_URL and" >&2
    echo "  STELLAR_NETWORK_PASSPHRASE (plus STELLAR_RPC_HEADERS for a keyed" >&2
    echo "  provider), or 'stellar network add' one. See docs/mainnet-rpc.md." >&2
  fi
  exit 1
fi
SERVED_PASSPHRASE="$(jq -r '.passphrase // empty' <<<"$NETWORK_INFO")"
if [[ "$SERVED_PASSPHRASE" != "$EXPECTED_PASSPHRASE" ]]; then
  echo "error: the RPC endpoint does not serve '$NETWORK'" >&2
  echo "  expected passphrase: $EXPECTED_PASSPHRASE" >&2
  echo "  endpoint serves:     ${SERVED_PASSPHRASE:-<none reported>}" >&2
  echo "  check STELLAR_RPC_URL / STELLAR_NETWORK_PASSPHRASE in your environment" >&2
  exit 1
fi
echo "rpc ok: endpoint serves '$NETWORK'"

mkdir -p "$DEPLOYMENTS_DIR"

# The vault's constructor pins its collateral token. Check it before uploading.
if [[ "$CONTRACT" == "vault" && -z "${VAULT_COLLATERAL:-}" ]]; then
  echo "error: VAULT_COLLATERAL must be set (the vault's constructor pins its collateral token)" >&2
  exit 1
fi

# The factory's constructor pins the wasm every wallet it deploys will run,
# so that hash is the smart-wallet's, not the factory's own. Check its
# inputs before uploading anything.
if [[ "$CONTRACT" == "smart-wallet-factory" ]]; then
  ADMIN="${FACTORY_ADMIN:-$SOURCE}"
  ORIGIN="${FACTORY_ORIGIN:-}"
  if [[ -z "$ORIGIN" ]]; then
    echo "error: FACTORY_ORIGIN must be set (the factory's constructor pins it)" >&2
    exit 1
  fi
  SMART_WALLET_WASM="$WASM_DIR/polaris_smart_wallet.wasm"
  if [[ ! -f "$SMART_WALLET_WASM" ]]; then
    echo "error: wasm not found at $SMART_WALLET_WASM (build it first)" >&2
    exit 1
  fi
  echo "uploading smart-wallet wasm (pinned by the factory)..."
  SMART_WALLET_HASH="$(stellar contract upload \
    --network "$CLI_NETWORK" \
    --source "$SOURCE" \
    --wasm "$SMART_WALLET_WASM")"
  echo "smart-wallet wasm hash: $SMART_WALLET_HASH"
fi

# Upload the wasm and capture its hash.
echo "uploading $CONTRACT wasm..."
WASM_HASH="$(stellar contract upload \
  --network "$CLI_NETWORK" \
  --source "$SOURCE" \
  --wasm "$WASM")"
echo "wasm hash: $WASM_HASH"

# Constructor arguments, where the contract takes any. The factory and vault
# are configured atomically with the deploy. mock-redstone's admin is the only
# account that may call its setters: it must be the account polaris-oracle
# signs `set_price` with.
CTOR_ARGS=()
if [[ "$CONTRACT" == "smart-wallet-factory" ]]; then
  echo "admin=$ADMIN, origin=$ORIGIN"
  CTOR_ARGS=(-- --admin "$ADMIN" --wasm_hash "$SMART_WALLET_HASH" --origin "$ORIGIN")
elif [[ "$CONTRACT" == "vault" ]]; then
  VAULT_ADMIN_ADDR="${VAULT_ADMIN:-$SOURCE}"
  echo "admin=$VAULT_ADMIN_ADDR, collateral=$VAULT_COLLATERAL"
  CTOR_ARGS=(-- --admin "$VAULT_ADMIN_ADDR" --collateral "$VAULT_COLLATERAL")
elif [[ "$CONTRACT" == "mock-redstone" ]]; then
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

# Remaining setup for contracts that still use a separate initialize.
case "$CONTRACT" in
  market|perpetual)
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
