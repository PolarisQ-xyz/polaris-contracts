# Runbook: what to do when a market can't settle

This runbook covers every error a market can return from the settlement
paths (`settle`, `settle_via_reflector`, and the RedStone third leg) and
tells an operator whether the failure is **transient** (retry / switch
path) or **permanent** (stop retrying; wait for `cancel`).

Error codes are defined in [`ERRORS.md`](../../ERRORS.md).

## TL;DR

- **Transient** (`FuturePrice`, `StalePrice`, `ReflectorPriceStale`,
  missing Lazer access): retry after the oracle feed catches up, or switch
  to `settle_via_reflector` if the Lazer path is blocked.
- **Permanent** (`OracleDivergence`, `*DecimalsDriftedSinceInit`): do not
  keep retrying. The market cannot settle on the current oracle config.
  Wait for the grace period to elapse and call `cancel`.
- **`cancel` becomes callable at `expiry + grace_period`** (see
  `contracts/market/src/lib.rs:50-66`). `cancel` is **permissionless** —
  anyone (operator, holder, or a bot) can call it once the window opens.

## Before you start: what to check

For any failing market, gather these three reads first:

1. **`get_market`** — confirm `expiry`, `grace_period`, current status
   (`Active` / `Settled` / `Cancelled`), and the configured oracle feeds.
2. **`get_redstone_oracle`** (or the configured Reflector/RedStone feed
   address) — confirm the second-oracle contract is the one you expect.
3. **`decimals()`** on each oracle feed — confirm the on-chain decimals
   still match the values pinned at `initialize`.

## Error-by-error guidance

### `FuturePrice`

- **Class:** transient (timing).
- **Meaning:** the submitted price update's timestamp is after the
  market's `expiry` (or the oracle's clock is ahead of the market).
- **Check:** `get_market` → `expiry`; compare against the oracle
  timestamp in the price update.
- **Action:** wait until the oracle timestamp is at/after `expiry`, then
  retry `settle`. Do **not** submit a price update stamped before expiry.

### `StalePrice`

- **Class:** transient (timing).
- **Meaning:** the Lazer price update is older than the market's
  freshness window.
- **Check:** the timestamp in the price update vs. the market's
  freshness requirement; confirm the Lazer relay is publishing.
- **Action:** fetch a fresh signed Lazer update and retry `settle`. If
  Lazer is down, switch to `settle_via_reflector`.

### `ReflectorPriceStale`

- **Class:** transient (timing).
- **Meaning:** the Reflector feed's `lastprice` is stale relative to the
  market's freshness window.
- **Check:** `get_redstone_oracle` / Reflector feed address; read the
  feed's `lastprice` timestamp.
- **Action:** wait for Reflector to publish a fresh price and retry
  `settle_via_reflector`. If Reflector is down, retry the Lazer path
  (`settle`) instead.

### Reflector `lastprice` moving past expiry

- **Class:** transient (timing).
- **Meaning:** the Reflector feed's `lastprice` timestamp has not yet
  crossed the market's `expiry`.
- **Check:** `get_market` → `expiry`; Reflector `lastprice` timestamp.
- **Action:** wait until Reflector's `lastprice` is at/after `expiry`,
  then retry `settle_via_reflector`.

### `OracleDivergence`

- **Class:** permanent for the current oracle state.
- **Meaning:** the primary (Lazer) and second (Reflector/RedStone) oracles
  disagree beyond the configured tolerance.
- **Check:** `get_market` for the configured tolerance; read both feeds'
  prices and `decimals()`.
- **Action:** do **not** keep retrying — the divergence is a data
  disagreement, not a timing issue. If the divergence persists past the
  grace period, wait for `expiry + grace_period` and call `cancel`
  (permissionless).

### `*DecimalsDriftedSinceInit` (e.g. `LazerDecimalsDriftedSinceInit`,
`ReflectorDecimalsDriftedSinceInit`, `RedstoneDecimalsDriftedSinceInit`)

- **Class:** permanent. The decimals pin cannot be updated after
  `initialize`.
- **Meaning:** an oracle feed's `decimals()` no longer matches the value
  pinned at market initialization.
- **Check:** call `decimals()` on each configured oracle feed and compare
  against the pinned values in `get_market`.
- **Action:** stop retrying — this market can never settle on the current
  config. Wait for `expiry + grace_period` and call `cancel`
  (permissionless).

### Missing Lazer access

- **Class:** transient / operational.
- **Meaning:** the operator cannot obtain a signed Lazer price update
  (credentials, relay outage, or access revoked).
- **Check:** confirm Lazer credentials and relay health.
- **Action:** switch to `settle_via_reflector` (the second settlement
  path) while Lazer access is restored. If neither path can produce a
  valid price before the grace period ends, wait for `cancel`.

## When `cancel` becomes callable

`cancel` is callable once the market's `expiry + grace_period` has
elapsed without a successful settlement (see
`contracts/market/src/lib.rs:50-66`). It is **permissionless**: any
account can call it — no admin key is required. Calling `cancel` refunds
holders pro-rata from the market's collateral.

## Decision flow

1. Read `get_market`, `get_redstone_oracle`, and each feed's `decimals()`.
2. If the error is `FuturePrice` / `StalePrice` / `ReflectorPriceStale` /
   `lastprice` past expiry / missing Lazer access → **retry or switch
   path**.
3. If the error is `OracleDivergence` or `*DecimalsDriftedSinceInit` →
   **stop retrying**; wait for `expiry + grace_period`, then call
   `cancel`.
4. If `expiry + grace_period` has already passed and settlement still
   fails → call `cancel` (permissionless).
