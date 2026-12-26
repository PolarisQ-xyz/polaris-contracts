# Storage layout

This document is the single source of truth for every Soroban storage key used
by Polaris contracts: which storage class it lives in (instance vs.
ephemeral vs. persistent), its value type, and its TTL bump policy. It also
records the rules that must be followed when changing storage.

If you add, remove, or change a key, update this file in the same PR. See the
"Changing storage" checklist in `CONTRIBUTING.md`.

## Storage classes and TTL policy

Soroban has three storage classes:

- **Instance** — lives alongside the contract instance. Bumped together with
the instance entry. Use for small, frequently-read config that must always be
available.
- **Persistent** — survives archival; must be explicitly bumped or it can be
archived and require a restore. Use for balances and long-lived per-user data.
- **Temporary** — expires and is never restored. Not used by Polaris today.

All Polaris contracts use the same bump constants (defined per crate):

| Constant         | Value     | Meaning                          |
| ---------------- | --------- | -------------------------------- |
| `BUMP_TO`        | `535_680` | Bump to ~31 days at 5s/ledger    |
| `BUMP_THRESHOLD` | `500_000` | Bump when remaining TTL is below |

**Policy:** every write to instance or persistent storage calls
`extend_ttl(BUMP_THRESHOLD, BUMP_TO)` on the affected key (or on the instance
entry for instance storage). Reads do not bump. There is no temporary storage
in use.

## The never-change-struct-shape rule

`#[contracttype]` structs are serialized with their field order and names baked
into the on-chain XDR. **Changing the shape of a struct that is already stored
in a deployed contract breaks deserialization of every existing entry** — the
contract will fail to read its own state after upgrade.

Rules:

1. Never add, remove, reorder, or rename fields on a struct that is stored in
   instance or persistent storage (e.g. market's `Market`, `RedstoneOracle`; perpetual's `Perpetual`,
   `PriceOracleConfig`; the shared `OracleFeedConfig` embedded in them).
2. To add a field, introduce a **new storage key** holding the new value, and
   read it with a default when absent. This is why `DataKey::Paused` is its own
   key rather than a `Market` field.
3. Never change the discriminant or variant set of a stored enum in a way that
   renumbers existing variants.

### The `Option<CustomStruct>` gotcha

Soroban's `#[contracttype]` struct-field conversion cannot handle
`Option<CustomStruct>` fields (see the comment on perpetual's
`DataKey::PriceOracle`). Optional oracle configs therefore live under their own
`DataKey` variants (market's `DataKey::Redstone` holding a `RedstoneOracle`,
perpetual's `DataKey::PriceOracle` holding a `PriceOracleConfig`) and are read
with instance storage's `get()`, which returns `Option<T>`; a missing key means
"not configured". Do not move them back into the parent struct. The mandatory
Reflector config (`OracleFeedConfig`) is a plain, non-optional field of
`Market` / `PriceOracleConfig`, not its own key.

## polaris-market (`contracts/market`)

Storage key enum: `DataKey` (`contracts/market/src/lib.rs`). Instance writes are
followed by `touch` (instance bump); persistent writes bump the written key.

| Key                             | Class      | Value type       | Written by | Notes / TTL |
| ------------------------------- | ---------- | ---------------- | ---------- | ----------- |
| `DataKey::Market`               | instance   | `Market`         | `initialize`, `split`, `merge`, `buy`, `sell`, `settle`, `settle_via_reflector`, `cancel`, `redeem`, `accept_admin` | Holds all config (admin, oracle feeds incl. `reflector: OracleFeedConfig`, fees, expiry), status and AMM reserves (`pool_yes`/`pool_no`). **Never change `Market`'s shape.** |
| `DataKey::Balance(Prediction, Address)` | persistent | `i128` | `split`, `merge`, `buy`, `sell`, `transfer`, `cancel` (treasury sweep), `redeem` | Per-holder YES/NO share balance. Removed when set to `0`; bumped on every non-zero write. |
| `DataKey::Redstone`             | instance   | `RedstoneOracle` | `initialize` (only if a Redstone oracle is supplied) | Optional; own key due to the `Option<CustomStruct>` gotcha. |
| `DataKey::Paused`               | instance   | `bool`           | `pause`, `unpause` | Absent means not paused. Own key for upgrade compatibility. |
| `DataKey::PendingAdmin`         | instance   | `Address`        | `propose_admin` (set), `accept_admin` (removed) | Present only between a proposal and its acceptance. |

## polaris-perpetual (`contracts/perpetual`)

Storage key enum: `DataKey` (`contracts/perpetual/src/lib.rs`).

| Key                             | Class      | Value type          | Written by | Notes / TTL |
| ------------------------------- | ---------- | ------------------- | ---------- | ----------- |
| `DataKey::Market`               | instance   | `Perpetual`         | `initialize`, `set_fee_curve`, `split`, `merge`, `buy`, `sell`, `record_price_checkpoint`, `terminate`, `redeem` | Config, status, reserves and last checkpoint price. **Never change `Perpetual`'s shape.** |
| `DataKey::Balance(Prediction, Address)` | persistent | `i128` | `split`, `merge`, `buy`, `sell`, `transfer`, `terminate` (treasury sweep), `redeem` | Per-holder YES/NO share balance. Removed when set to `0`; bumped on every non-zero write. |
| `DataKey::PriceOracle`          | instance   | `PriceOracleConfig` | `initialize` (only if a price oracle is supplied) | Optional; own key due to the `Option<CustomStruct>` gotcha. |
| `DataKey::Paused`               | instance   | `bool`              | `pause`, `unpause` | Absent means not paused. |

## polaris-vault (`contracts/vault`)

Storage keys are `Symbol`s (via `symbol_short!`). All are instance storage
except `markets`, which is persistent and keyed per market; there is no
per-holder state.

| Key (Symbol) | Constant                      | Class    | Value type     | Notes / TTL |
| ------------ | ----------------------------- | -------- | -------------- | ----------- |
| `admin`      | `STORAGE_KEY_ADMIN`           | instance | `Address`      | Set by `initialize`, replaced by `accept_admin`. |
| `token`      | `STORAGE_KEY_TOKEN`           | instance | `Address`      | Underlying token, set by `initialize`. |
| `balance`    | `STORAGE_KEY_BALANCE`         | instance | `i128`         | Single vault-wide balance (not per holder); `deposit` adds, `withdraw` subtracts. |
| `total`      | `STORAGE_KEY_TOTAL_DEPOSITED` | instance | `i128`         | Cumulative total ever deposited; only `deposit` increases it. |
| `pending`    | `STORAGE_KEY_PENDING_ADMIN`   | instance | `PendingAdmin` | Set by `propose_admin`; removed by `accept_admin` / `cancel_admin_proposal` or on expiry. |
| `markets`    | `STORAGE_KEY_MARKETS`         | persistent | `bool`       | Keyed by `(markets, market Address)`; set to `true` by `seed_market`, read by `is_market_seeded`. TTL bumped on every write. |

## polaris-smart-wallet (`contracts/smart-wallet`)

Storage keys are `Symbol`s (via `symbol_short!`). All are written once by `init`.

| Key (Symbol) | Constant                 | Class    | Value type    | Notes / TTL |
| ------------ | ------------------------ | -------- | ------------- | ----------- |
| `pk`         | `STORAGE_KEY_PK`         | instance | `BytesN<65>`  | Uncompressed secp256r1 passkey public key. |
| `origin`     | `STORAGE_KEY_ORIGIN`     | instance | `Bytes`       | WebAuthn origin. |
| `rpidhash`   | `STORAGE_KEY_RP_ID_HASH` | instance | `BytesN<32>`  | SHA-256 of the relying-party id. |

## polaris-smart-wallet-factory (`contracts/smart-wallet-factory`)

Storage keys are `Symbol`s (via `symbol_short!`). All are written once by
`initialize`. There is no deployment counter.

| Key (Symbol) | Constant                 | Class    | Value type   | Notes / TTL |
| ------------ | ------------------------ | -------- | ------------ | ----------- |
| `wasm`       | `STORAGE_KEY_WASM_HASH`  | instance | `BytesN<32>` | Wallet wasm hash used by `deploy`. |
| `origin`     | `STORAGE_KEY_ORIGIN`     | instance | `Bytes`      | WebAuthn origin passed to each deployed wallet. |
| `admin`      | `STORAGE_KEY_ADMIN`      | instance | `Address`    | Factory admin. |

## Archival and restore planning

The persistent keys above are the ones that can be archived and must be
restored before they can be read again:

- `market`: `DataKey::Balance(Prediction, Address)`
- `perpetual`: `DataKey::Balance(Prediction, Address)`
- `vault`: `(markets, Address)`

Smart-wallet and factory use instance storage only.

Instance storage is bumped together with the contract instance entry; if the
instance is archived, restoring the instance restores all instance keys.
