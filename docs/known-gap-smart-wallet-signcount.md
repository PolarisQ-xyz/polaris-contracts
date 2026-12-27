# Known gap: smart-wallet WebAuthn signCount (clone detection)

Tracking note for issue #9. Status: **open, not implemented in this change.**

`contracts/smart-wallet` stores a single public key set at `init` and keeps no
authenticator `signCount` state. `__check_auth` verifies only the signature and
challenge binding, so a cloned or exfiltrated passkey can replay assertions
without any on-chain signal.

## Planned fix (from the issue)

- Store `last_sign_count: u32` (initially 0) in wallet storage.
- Parse `signCount` from `authenticatorData` (bytes 33..37, big-endian) in
  `__check_auth` and require it to be strictly greater than the stored value;
  reject (not warn) otherwise, then persist the new value.
- Frontend: forward `authenticatorData` as returned by
  `navigator.credentials.get()` (already present, currently unparsed).

## Caveats to settle before implementing

- Many authenticators (including some platform passkeys) always report
  `signCount = 0`. A strict "must increase" rule would lock those users out, so
  the policy for a constant-zero counter needs a decision.
- The check changes the `Signature`/storage layout and therefore needs a
  redeploy or migration plan (see `docs/redeploy-vs-patch.md`).

This file exists so the gap is tracked outside the module doc comment, as was
done for the vault admin-rotation gap (#4).
