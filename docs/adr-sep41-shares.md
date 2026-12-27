# ADR: SEP-41 shares (issue #28)

Status: partially implemented. Only the token contract exists; the market does not use it yet.

## Decision

Per-market-per-side deployment: one `polaris-share-token` instance for YES and one for NO of each
market, with the market contract as the only minter. This matches the existing per-user pattern in
`smart-wallet-factory`, keeps each token's bookkeeping trivial, and is a standard SEP-41 surface
that wallets and DEXes understand. A single multi-asset contract was rejected for now because it
is not SEP-41 shaped (balances keyed by an extra id) and wallets could not list it.

## Implemented

- `contracts/share-token`: `balance`, `transfer`, `approve`, `allowance`, `transfer_from`, `burn`,
  `burn_from`, `name`, `symbol`, `decimals`, plus a minter-only `mint`. Unit tests included.
  It takes plain `Address` for `to` (no muxed addresses), and emits no events yet.

## NOT done (and why)

- Market integration (mint on buy, burn on sell/redeem). This touches the market's storage and
  ABI and its AMM paths; it needs compiling and fuzzing, so it is left for a follow-up.
- Migration of existing `DataKey::Balance` entries. Open question: replace the internal ledger
  entirely (preferred, to avoid two sources of truth) vs layering on top.
- Cost of the extra cross-contract call per `buy`/`sell` has not been measured.
- Token deployment from the market/factory (wasm hash, salt per market+side).

AMM pricing math is unchanged.
