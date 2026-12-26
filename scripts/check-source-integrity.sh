#!/usr/bin/env bash
# Fail if any tracked file contains a tool truncation placeholder or a
# leftover merge-conflict marker. Run as the first CI step (#279).
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

# Matches `/* … truncated N chars … */` placeholders and conflict markers.
# Test vectors such as `CDJ_TRUNCATED` don't match: the pattern needs
# lowercase `truncated` followed by a char count.
PATTERN='truncated [0-9]+ chars|^<<<<<<< |^>>>>>>> |^=======$'

# The note excluded below quotes a placeholder on purpose, to document the
# bug it describes.
if git grep -nIE "$PATTERN" -- . ':!scripts/check-source-integrity.sh' \
  ':!docs/note-smart-wallet-clientdata-parse-error-test.md'; then
  echo "error: truncation placeholder or merge-conflict marker found (see above)" >&2
  exit 1
fi
echo "source integrity OK"
