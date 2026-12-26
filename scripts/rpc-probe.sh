#!/usr/bin/env bash
# Probe a Stellar RPC endpoint at a fixed request rate and report whether it
# keeps up: HTTP status counts, JSON-RPC errors, and latency percentiles.
#
# Usage: scripts/rpc-probe.sh <rpc-url> [rps] [seconds]
#
#   <rpc-url>  the endpoint to probe (keyed provider URLs are fine)
#   [rps]      requests started per second            (default 10)
#   [seconds]  how long to keep that rate up          (default 60)
#
# Set RPC_HEADER to send one extra header, e.g. a provider key that goes in
# a header rather than the URL:
#
#   RPC_HEADER="x-api-key: $KEY" scripts/rpc-probe.sh https://… 26 60
#
# Each request is `getLatestLedger`. It is read-only and the cheapest call
# Stellar RPC serves, so this measures the plan's rate limit and the
# endpoint's latency, not method cost. Exits 0 only if every request came
# back HTTP 200 with a JSON-RPC result. Anything else (429, 5xx, a timeout,
# or a JSON-RPC error inside a 200) exits 1.
#
# This is the acceptance check in docs/mainnet-rpc.md. Run it against the
# plan you are about to rely on, at the peak rate the traffic model gives.
# Don't run it against someone else's free public endpoint at high rates.
set -euo pipefail

URL="${1:-}"
RPS="${2:-10}"
SECONDS_TO_RUN="${3:-60}"

if [[ -z "$URL" ]]; then
  echo "usage: $0 <rpc-url> [rps] [seconds]" >&2
  exit 1
fi
if ! [[ "$RPS" =~ ^[1-9][0-9]*$ && "$SECONDS_TO_RUN" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: rps and seconds must be positive integers" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

BODY='{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}'
HEADER_ARGS=()
if [[ -n "${RPC_HEADER:-}" ]]; then
  HEADER_ARGS=(-H "$RPC_HEADER")
fi

one_request() {
  local n="$1"
  # A timeout or connection failure makes curl print code 000.
  curl -s -m 10 -o "$WORK/$n.body" -w '%{http_code} %{time_total}\n' \
    -H 'Content-Type: application/json' ${HEADER_ARGS[@]+"${HEADER_ARGS[@]}"} \
    -d "$BODY" "$URL" >"$WORK/$n.meta" 2>/dev/null || true
}

echo "probing at $RPS req/s for ${SECONDS_TO_RUN}s ($((RPS * SECONDS_TO_RUN)) requests)..."
n=0
for ((s = 0; s < SECONDS_TO_RUN; s++)); do
  for ((r = 0; r < RPS; r++)); do
    one_request "$n" &
    n=$((n + 1))
  done
  sleep 1
done
wait

TOTAL="$n"
cat "$WORK"/*.meta >"$WORK/all.meta" 2>/dev/null || : >"$WORK/all.meta"

echo
echo "HTTP status counts:"
awk '{print $1}' "$WORK/all.meta" | sort | uniq -c | sed 's/^/  /'
MISSING=$((TOTAL - $(wc -l <"$WORK/all.meta")))
if ((MISSING > 0)); then
  echo "  $MISSING no response recorded"
fi

# A 200 without a JSON-RPC "result" is a failure too: some providers answer
# a rate-limited request with HTTP 200 and a JSON-RPC error.
OK=0
for ((i = 0; i < TOTAL; i++)); do
  if [[ -f "$WORK/$i.meta" ]] && [[ "$(cut -d' ' -f1 "$WORK/$i.meta")" == "200" ]] \
    && grep -q '"result"' "$WORK/$i.body" 2>/dev/null; then
    OK=$((OK + 1))
  fi
done

echo
echo "latency of HTTP 200 responses (seconds):"
awk '$1 == "200" {print $2}' "$WORK/all.meta" | sort -n | awk '
  { v[NR] = $1 }
  END {
    if (NR == 0) { print "  none"; exit }
    p50 = v[int((NR - 1) * 0.50) + 1]
    p95 = v[int((NR - 1) * 0.95) + 1]
    printf "  p50 %.3f  p95 %.3f  max %.3f\n", p50, p95, v[NR]
  }'

echo
echo "succeeded: $OK / $TOTAL"
if ((OK != TOTAL)); then
  echo "FAIL: $((TOTAL - OK)) request(s) were rate-limited, errored or timed out" >&2
  exit 1
fi
echo "PASS"
