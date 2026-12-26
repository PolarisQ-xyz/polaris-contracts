# Changelog

All notable changes to the Polaris contracts are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Each release section records the wasm hashes of the deployed contracts
(matching `interface/wasm/SHA256SUMS`), the ABI changes (entrypoints,
errors, events) and any storage-shape changes. Consumers that pin
`MARKET_WASM_HASH` / `PERPETUAL_WASM_HASH` (e.g. `polaris-oracle`) can use
this file to look up what changed alongside a hash.

## [Unreleased] (next: 0.2.0)

### Changed (breaking)

- `market::Error` variant names renamed (#58). The `u32` codes are
  unchanged, so deployed instances and code-based matching are not
affected; only code matching on variant *names* breaks:
  - `MarketNotOpen` → `MarketSettledOrCancelled` (9)
  - `TradingClosed` → `MarketExpiredAwaitingSettlement` (10)
  - `ReflectorDecimalsInvalid` → `ReflectorDecimalsOutOfRange` (26)
  - `ReflectorDecimalsChanged` → `ReflectorDecimalsDriftedSinceInit` (29)
  - `RedstoneDecimalsInvalid` → `RedstoneDecimalsOutOfRange` (32)
  - `RedstoneDecimalsChanged` → `RedstoneDecimalsDriftedSinceInit` (33)
- `perpetual::Error` variant names renamed (#59), under `perpetual`'s own
  codes (names only):
  - `ReflectorDecimalsInvalid` → `ReflectorDecimalsOutOfRange` (22)
  - `ReflectorDecimalsChanged` → `ReflectorDecimalsDriftedSinceInit` (25)
  - `RedstoneDecimalsInvalid` → `RedstoneDecimalsOutOfRange` (28)
  - `RedstoneDecimalsChanged` → `RedstoneDecimalsDriftedSinceInit` (29)
- Event payloads changed: consumers that decoded event payloads as a bare
  `i128` must be updated (see the "Event schema" section of the README).

### Added

- `market::Client::get_pool_growth` and the `market::PoolGrowth` type (#31).

### Storage

- No storage-shape changes in this release.

## [0.1.0]

Initial release. Wasm hashes are the ones listed in `interface/wasm/SHA256SUMS`
for this release (see the README wasm hash table for the current values).

### Added

- `polaris-market`, `polaris-perpetual`, `polaris-vault`,
  `polaris-smart-wallet` and `polaris-smart-wallet-factory` interfaces.
- `polaris-interface` crate with typed Soroban clients and vendored wasm.
