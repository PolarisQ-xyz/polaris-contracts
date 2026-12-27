#!/usr/bin/env bash
# Validate deployment records against the schema scripts/deploy.sh writes.
#
# Usage: scripts/check-deployments.sh [file...]   (default: deployments/*.json)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ $# -eq 0 ]]; then
  set -- "$REPO_ROOT"/deployments/*.json
fi

STATUS=0
for FILE in "$@"; do
  if jq -e --arg network "$(basename "$FILE" .json)" '
    def contract_id: type == "string" and test("^C[A-Z2-7]{55}$");
    (keys == ["contracts", "generated_from", "network"])
    and .network == $network
    and (.generated_from | type == "string")
    and (.contracts | type == "array")
    and all(.contracts[];
      (keys == ["contract", "deployed_at", "id", "superseded_by", "wasm_hash"])
      and (.contract | IN("market", "perpetual", "vault", "factory", "mock-redstone", "mock-lazer"))
      and (.id | contract_id)
      and (.wasm_hash | type == "string" and test("^[0-9a-f]{64}$"))
      and (.deployed_at | type == "string" and test("^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}Z$"))
      and (.superseded_by | . == null or contract_id))
  ' "$FILE" > /dev/null; then
    echo "ok: $FILE"
  else
    echo "error: $FILE does not match the deployments schema" >&2
    STATUS=1
  fi
done
exit $STATUS
