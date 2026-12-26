# Threat model

See also: [Settlement failure runbook](runbooks/settlement-failure.md) — what to do
when a market can't settle.

This document is the single source of truth for the trust assumptions of the
contracts in this repository. It lists every actor, what they can do per
contract, the worst case if they are malicious or compromised, the mitigations
that exist today, and the risks we knowingly accept.

Auditors (#16) and the mainnet checklist (#15) should use this document to
verify each role's reach. If a change alters who can do what, update this file
in the same PR.

## Scope

Contracts covered:

| Contract | Path |
| --- | --- |
| `ctf-math` | `contracts/ctf-math` |
| `market` | `contracts/market` |
| `perpetual` | `contracts/perpetual` |
| `vault` | `contracts/vault` |
| `smart-wallet` | `contracts/smart-wallet` |
| `smart-wallet-factory` | `contracts/smart-wallet-factory` |
| mock contracts (`mock-lazer`, `mock-redstone`) | `contracts/mock-lazer`, `contracts/mock-redstone` |

Oracle providers covered: **Pyth / Lazer**, **Reflector**, and **RedStone**.

## Actors

| Actor | Trust level |
| --- | --- |
| Market admin | Trusted only to pause/unpause and rotate admin; not for funds or oracles |
| Perpetual admin | Trusted for lifecycle, not for funds |
| Vault admin | **Fully trusted** — controls all pooled funds |
| Factory admin | Trusted only at initialization |
| Any user | Untrusted; can call permissionless entry points |
| Pyth / Lazer operator | Trusted to be honest and not collude |
| Reflector operator | Trusted to be honest and not collude |
| RedStone operator | Trusted to be honest and not collude |

## Capabilities per contract

Each table lists every state-changing `pub fn` of the contract, who may call
it, and how that is enforced. Read-only getters (`get_*`, `is_paused`,
`preview_*`, `resolve*`, `is_deployed`) are omitted: they are callable by anyone
and change nothing.

### `ctf-math`

Library crate (no contract, no storage, no admin). Mostly pure math, but
`verify_oracle_corroboration` (via the `sep40` client) makes **read-only
external calls** to the SEP-40 oracles (Reflector, RedStone) passed to it by
`market` / `perpetual`.

- **Actors:** none of its own; it runs in the caller's context.
- **Worst case:** a bug here mis-prices trades or mis-validates oracle prices in
  both `market` and `perpetual`. A malicious oracle passed in can return
  arbitrary values; the function fails closed on unavailable, stale, or
  decimals-changed readings.
- **Mitigations:** unit tests; callers validate inputs and own every storage
  write and `require_auth()`.
- **Accepted risks:** oracle honesty (see "Oracle providers").

### `market`

Every parameter (admin, treasury, oracle addresses — `lazer_contract`,
`feed_id`, Reflector `OracleFeedConfig`, optional RedStone — fees, expiry, grace
period) is fixed at `initialize`. There is no entrypoint that changes oracle
configuration or market parameters afterwards.

| Entrypoint | Who can call | Auth |
| --- | --- | --- |
| `initialize` | anyone, once | `admin.require_auth()` |
| `pause` / `unpause` | admin | `require_admin` (identity check + `require_auth`) |
| `propose_admin` | admin | `require_admin` |
| `accept_admin` | proposed admin | `new_admin.require_auth()` |
| `split`, `merge`, `buy`, `sell`, `redeem` | any user (own balances) | `user.require_auth()` |
| `transfer` | holder | `from.require_auth()` |
| `settle`, `settle_via_reflector` | anyone, after expiry | none (oracle-verified) |
| `cancel` | anyone, after `expiry + grace_period` | none |

- **Worst case (admin malicious/compromised):** the admin can pause trading
  to grief users and hand the admin role to another address. The admin
  **cannot** redirect oracles, change fees or parameters, or move user funds
  after `initialize`.
- **Worst case (deployer/initializer malicious):** `initialize` can point the
  market at an attacker-controlled `lazer_contract` or SEP-40 oracle, which
  effectively chooses the settlement price. Users must verify a market's
  oracle configuration (`get_market`, `get_redstone_oracle`) before trading.
- **Worst case (permissionless caller malicious):** `settle`,
  `settle_via_reflector`, and `cancel` can only do what the contract already
  permits; they cannot fabricate outcomes beyond what the configured oracles
  report.
- **Mitigations:** oracle config immutable after init; timestamp windows,
  tolerance bounds, decimals pinning and cross-oracle corroboration constrain
  which price is accepted.
- **Accepted risks:** the initializer is trusted to configure legitimate oracle
  contracts (see the mock-lazer network guard issue). Timestamp-window and
  tolerance-bound gaps found during audit are tracked as follow-up issues.

### `perpetual`

| Entrypoint | Who can call | Auth |
| --- | --- | --- |
| `initialize` | anyone, once | `admin.require_auth()` |
| `pause` / `unpause` | admin | `m.admin.require_auth()` |
| `set_fee_curve` | admin | `m.admin.require_auth()`; decrease-only, while open |
| `terminate` | admin | identity check + `admin.require_auth()` |
| `split`, `merge`, `buy`, `sell`, `redeem` | any user (own balances) | `user.require_auth()` |
| `transfer` | holder | `from.require_auth()` |
| `record_price_checkpoint` | anyone | none (oracle-verified) |

- **Worst case (admin malicious/compromised):** the admin can pause trading,
  lower the fee curve (never raise it), and terminate the perpetual, sweeping
  the AMM pool to the treasury and forcing wind-down via `redeem`. The admin
  cannot change oracle configuration after `initialize` or move user balances
  directly.
- **Mitigations:** `set_fee_curve` is decrease-only; termination is a one-way
  lifecycle action with a documented `redeem` path; checkpoints are purely
  informational and require Lazer + Reflector + RedStone agreement.
- **Accepted risks:** the admin is trusted to terminate only for legitimate
  reasons (e.g. oracle failure); the initializer is trusted to configure
  legitimate oracles.

### `vault`

| Entrypoint | Who can call | Auth |
| --- | --- | --- |
| `initialize` | first caller, once | none |
| `deposit` | anyone | `from.require_auth()` |
| `withdraw` | admin | identity check + `admin.require_auth()` |
| `propose_admin` / `cancel_admin_proposal` | admin | identity check + `current_admin.require_auth()` |
| `accept_admin` | proposed admin, before expiry | `new_admin.require_auth()` |

- **Worst case (admin malicious/compromised):** `withdraw` sends the vault's
  balance to any address — total loss of pooled funds. This is the
  highest-trust role in the system.
- **Worst case (front-run initialize):** `initialize` is unauthenticated, so
  deploy and initialize atomically.
- **Mitigations:** two-step, expiring admin rotation; otherwise the admin is
  fully trusted by design.
- **Accepted risks:** vault depositors trust the vault admin. This must be
  called out in user-facing docs and in the mainnet checklist (#15).

### `smart-wallet`

| Entrypoint | Who can call | Auth |
| --- | --- | --- |
| `init` | first caller, once (the factory, at deploy) | none |
| `__check_auth` | Soroban host | WebAuthn secp256r1 signature by the stored passkey, bound to the stored origin / rp-id hash |

- **Worst case (passkey compromised):** loss of that wallet's funds only; no
  cross-wallet impact.
- **Mitigations:** per-wallet key; no shared state; `init` runs atomically in
  the factory's `deploy`.
- **Accepted risks:** standard passkey key-management risk borne by the owner.

### `smart-wallet-factory`

| Entrypoint | Who can call | Auth |
| --- | --- | --- |
| `initialize` | anyone, once | `admin.require_auth()` |
| `deploy` | anyone | none (address derived from the public key) |

- **Worst case (admin/initializer malicious):** at initialization, a malicious
  wasm hash or origin is baked into every wallet the factory deploys. After
  initialization there is no admin-gated entrypoint; the admin has no ongoing
  power.
- **Mitigations:** initialization is one-time; deployed wallets cannot be
  reconfigured.
- **Accepted risks:** trust in the factory admin is limited to the init window.

### Mock contracts (`mock-lazer`, `mock-redstone`)

- Test-only contracts. Not deployed to production.
- **Worst case:** none in production; in tests they return whatever the test
  configures.
- **Mitigations:** excluded from production deployments; the mock-lazer network
  guard issue tracks preventing accidental production use.
- **Accepted risks:** none, provided they are never deployed to mainnet.

## Oracle providers

All three oracle operators are **trusted to be honest and not to collude**.
A malicious or colluding oracle can report arbitrary prices, which flows into
`market` and `perpetual` settlement.

| Provider | Used by | Worst case if malicious/compromised | Mitigations | Accepted risks |
| --- | --- | --- | --- | --- |
| Pyth / Lazer | `market`, `perpetual` | Arbitrary prices → incorrect settlement and payouts | Timestamp windows and tolerance bounds; admin-selected `lazer_contract` | Operator honesty assumed; admin must select a legitimate contract |
| Reflector | `market` (`settle_via_reflector`) | Arbitrary prices → incorrect settlement. **If the market has no RedStone leg, Reflector alone decides settlement** (see below) | Same bounds as above; RedStone corroboration when `redstone` is `Some` | Operator honesty assumed; no collusion check at all when `redstone` is `None` |
| RedStone | `market`, `perpetual` | Arbitrary prices → incorrect settlement | Same bounds as above | Operator honesty assumed |

### Single-oracle settlement (no RedStone leg)

Markets without a RedStone leg: Reflector alone decides settlement via
`settle_via_reflector`. No second operator is consulted, so no collusion is
needed: a dishonest or compromised Reflector is sufficient to set the outcome.

Preconditions for this case:

- `redstone` was `None` in `initialize`. This is the testnet configuration,
  and nothing in the contract forces a RedStone leg on mainnet.
- Anyone can call `settle_via_reflector` once the market is settlement-ready,
  so the outcome is not gated on an operator or admin action.
- Reflector's own freshness, timestamp-window, and decimals-pin checks still
  apply, but they bound *when* and *how* a price is accepted, not *whether* the
  price is honest.

## Accepted risks summary

- Vault admin is fully trusted with pooled funds.
- Market/perpetual initializer can effectively choose prices by selecting
  `lazer_contract` / oracle addresses; these are immutable after `initialize`.
- Market admin can pause/unpause and rotate admin only.
- Perpetual admin can pause, lower fees, and terminate at will.
- Factory admin is trusted only during initialization.
- Pyth/Lazer, Reflector, and RedStone operators are trusted to be honest and
  not to collude.
- Markets initialized without a `redstone` leg (testnet, and any mainnet market
  deployed the same way) are settled by Reflector alone via
  `settle_via_reflector`. This needs no collusion, only a dishonest or
  compromised Reflector. Accepted until `redstone` is required on mainnet; see
  "Single-oracle settlement" under Oracle providers.
- Timestamp-window and tolerance-bound gaps found during audit are tracked as
  follow-up issues.

## Related issues

- #16 — independent audit (depends on this document)
- #15 — mainnet checklist (depends on this document)
- Mock-lazer network guard issue — prevents production use of mock oracles
