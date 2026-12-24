# Error-code reference

Every Polaris contract returns errors as `Error(Contract, #N)`, where `N` is
the numeric value of the contract's `Error` enum variant. **The same numeric
code means different things in different contracts** — always resolve a code
against the table for the contract that emitted it.

## Stability policy

Error codes are **append-only**. Existing numeric values are never renumbered
or reused, even if a variant is renamed or deprecated. New variants are added
with the next unused number. See `CONTRIBUTING.md`.

## `polaris-market`

| Code | Variant | Meaning | Returned by | Suggested user message |
| ---: | --- | --- | --- | --- |
| 1 | `NotInitialized` | Contract has not been initialized | any entrypoint before `initialize` | "Market is not set up yet." |
| 2 | `AlreadyInitialized` | `initialize` called twice | `initialize` | "Market is already set up." |
| 3 | `InvalidStrikePrice` | Strike price out of range | `initialize` | "Invalid strike price." |
| 4 | `InvalidExpiry` | Expiry not in the future, or more than 2 years (`MAX_EXPIRY_HORIZON_SECS`) past `now` | `initialize` | "Invalid expiry." |
| 5 | `InvalidGracePeriod` | Grace period is 0, or more than 30 days (`MAX_GRACE_PERIOD_SECS`) | `initialize` | "Invalid grace period." |
| 6 | `InvalidFeedId` | Pyth Lazer feed id invalid | `initialize` | "Invalid price feed." |
| 7 | `InvalidFeeBps` | Fee above `MAX_FEE_BPS` | `initialize`, `set_fee_curve` | "Fee is too high." |
| 8 | `InvalidLiquidity` | Initial liquidity invalid | `initialize` | "Invalid initial liquidity." |
| 9 | `MarketSettledOrCancelled` | Market is not in `Open` status | `split`, `merge`, `buy`, `sell`, `set_fee_curve`, `get_price`, `get_fee`, `get_pool_growth` | "This market is no longer open." |
| 10 | `MarketExpiredAwaitingSettlement` | Trading window has closed | `buy`, `sell` | "Trading has closed for this market." |
| 11 | `InvalidAmount` | Amount is zero or otherwise invalid | `split`, `merge`, `buy`, `sell`, `transfer` | "Enter a valid amount." |
| 12 | `InsufficientBalance` | Caller lacks the shares/collateral | `merge`, `sell`, `transfer` | "Insufficient balance." |
| 13 | `SlippageExceeded` | Trade output below `min_out` | `buy`, `sell` | "Price moved — slippage limit exceeded." |
| 14 | `ExpiryNotReached` | Settlement attempted before expiry | `settle`, `settle_via_reflector`, `preview_settlement`, `preview_settlement_via_reflector` | "Market has not expired yet." |
| 15 | `InvalidPayload` | Malformed oracle update payload | `settle`, `preview_settlement` | "Invalid price update." |
| 16 | `FeedNotFound` | Feed id not present in update | `settle`, `preview_settlement` | "Price feed not found in update." |
| 17 | `StalePrice` | Price older than freshness window | `settle`, `settle_via_reflector`, `preview_settlement`, `preview_settlement_via_reflector` | "Price update is stale." |
| 18 | `FuturePrice` | Price timestamped in the future | `settle`, `settle_via_reflector`, `preview_settlement`, `preview_settlement_via_reflector` | "Price update timestamp is invalid." |
| 19 | `GracePeriodNotElapsed` | `cancel` before `expiry + grace` | `cancel` | "Grace period has not elapsed." |
| 20 | `AlreadyFinalized` | Market already resolved/cancelled | `settle`, `settle_via_reflector`, `preview_settlement`, `preview_settlement_via_reflector`, `cancel` | "Market is already finalized." |
| 21 | `NotFinalized` | Market not yet resolved/cancelled | `redeem` | "Market is not finalized yet." |
| 22 | `NothingToRedeem` | Nothing to pay out: no winning shares on a resolved market, or fewer than 2 shares total on a cancelled market (`(yes + no) / 2 == 0`, e.g. a single unpaired share) | `redeem` | "Nothing to redeem." |
| 23 | `PoolDepthExceeded` | Trade would drain an AMM reserve | `buy`, `sell` | "Trade is too large for the current pool." |
| 24 | `ReflectorPriceUnavailable` | Reflector returned no price | `settle` | "Secondary oracle price unavailable." |
| 25 | `ReflectorPriceStale` | Reflector price too old | `settle` | "Secondary oracle price is stale." |
| 26 | `ReflectorDecimalsOutOfRange` | Reflector decimals out of range | `initialize`, `settle`, `preview_settlement` | "Secondary oracle misconfigured." |
| 27 | `OracleDivergence` | Lazer and secondary oracle disagree | `settle` | "Oracles disagree — settlement rejected." |
| 28 | `InvalidReflectorConfig` | Reflector config invalid at init | `initialize` | "Invalid secondary oracle config." |
| 29 | `ReflectorDecimalsDriftedSinceInit` | Reflector decimals changed since init | `settle` | "Secondary oracle changed — settlement rejected." |
| 30 | `RedstonePriceUnavailable` | RedStone returned no price | `settle` | "Third oracle price unavailable." |
| 31 | `RedstonePriceStale` | RedStone price too old | `settle` | "Third oracle price is stale." |
| 32 | `RedstoneDecimalsOutOfRange` | RedStone decimals out of range | `settle` | "Third oracle misconfigured." |
| 33 | `RedstoneDecimalsDriftedSinceInit` | RedStone decimals changed since init | `settle` | "Third oracle changed — settlement rejected." |
| 34 | `InvalidRedstoneConfig` | RedStone config invalid at init | `initialize` | "Invalid third oracle config." |
| 35 | `Paused` | Admin paused trading | `buy`, `sell` | "Trading is paused." |
| 36 | `InvalidRecipient` | `transfer` target is this contract | `transfer` | "Cannot send shares to the contract." |
| 37 | `InvalidCollateral` | Collateral token reports >18 decimals | `initialize` | "Unsupported collateral token." |
| 38 | `NoPendingAdmin` | No pending admin proposal | `accept_admin`, `cancel_admin_proposal` | "No admin change is pending." |
| 39 | `Unauthorized` | Caller is not the expected admin | `propose_admin`, `cancel_admin_proposal`, `accept_admin` | "Not authorized." |
| 40 | `ReflectorPriceFutureDated` | Reflector price timestamped ahead of ledger time | `settle`, `settle_via_reflector` | "Secondary oracle price timestamp is invalid." |
| 41 | `RedstonePriceFutureDated` | RedStone price timestamped ahead of ledger time | `settle`, `settle_via_reflector` | "Third oracle price timestamp is invalid." |
| 42 | `ProposalExpired` | Admin proposal older than its TTL (7 days) | `accept_admin` | "The admin change expired. Propose it again." |
| 43 | `FeeIncreaseNotAllowed` | `set_fee_curve` would raise a bound | `set_fee_curve` | "Fee settings may only be lowered." |

## `polaris-perpetual`

| Code | Variant | Meaning | Returned by | Suggested user message |
| ---: | --- | --- | --- | --- |
| 1 | `NotInitialized` | Contract not initialized | any entrypoint before `initialize` | "Market is not set up yet." |
| 2 | `AlreadyInitialized` | `initialize` called twice | `initialize` | "Market is already set up." |
| 3 | `InvalidFeeBps` | Fee above `MAX_FEE_BPS` or an inverted curve | `initialize`, `set_fee_curve` | "Invalid fee settings." |
| 4 | `InvalidLiquidity` | Initial liquidity invalid | `initialize` | "Invalid initial liquidity." |
| 5 | `InvalidFeedId` | Feed id is the unset value 0 | `initialize` | "Invalid price feed." |
| 6 | `MarketNotOpen` | Instance was terminated | split/merge/trade entrypoints, `get_price`, `get_fee` | "This market is no longer open." |
| 7 | `InvalidAmount` | Amount is zero or negative | `split`, `merge`, `buy`, `sell`, `transfer` | "Enter a valid amount." |
| 8 | `InsufficientBalance` | Caller lacks the shares | `merge`, `sell`, `transfer` | "Insufficient balance." |
| 9 | `SlippageExceeded` | Trade output below `min_out` | `buy`, `sell` | "Price moved — slippage limit exceeded." |
| 10 | `PoolDepthExceeded` | Trade would drain an AMM reserve | `buy`, `sell` | "Trade is too large for the current pool." |
| 11 | `NotFinalized` | `redeem` before `terminate` | `redeem` | "Market is not finalized yet." |
| 12 | `NothingToRedeem` | Caller holds no shares | `redeem` | "Nothing to redeem." |
| 13 | `AlreadyFinalized` | `terminate` called twice | `terminate` | "Market is already finalized." |
| 14 | `Unauthorized` | Caller is not the admin | `terminate` | "Not authorized." |
| 15 | `PriceOracleNotConfigured` | Checkpointing on an instance with no oracle | `record_price_checkpoint` | "No price oracle configured." |
| 16 | `InvalidPayload` | Malformed oracle update payload | `record_price_checkpoint` | "Invalid price update." |
| 17 | `FeedNotFound` | Feed id not present in update | `record_price_checkpoint` | "Price feed not found in update." |
| 18 | `StalePrice` | Price older than the freshness window | `record_price_checkpoint` | "Price update is stale." |
| 19 | `FuturePrice` | Price timestamped in the future | `record_price_checkpoint` | "Price update timestamp is invalid." |
| 20 | `ReflectorPriceUnavailable` | Reflector returned no price | `record_price_checkpoint` | "Secondary oracle price unavailable." |
| 21 | `ReflectorPriceStale` | Reflector price too old | `record_price_checkpoint` | "Secondary oracle price is stale." |
| 22 | `ReflectorDecimalsOutOfRange` | Reflector decimals out of range | `initialize`, `record_price_checkpoint` | "Secondary oracle misconfigured." |
| 23 | `OracleDivergence` | Lazer and Reflector disagree | `record_price_checkpoint` | "Oracles disagree — checkpoint rejected." |
| 24 | `InvalidReflectorConfig` | Reflector config invalid at init | `initialize` | "Invalid secondary oracle config." |
| 25 | `ReflectorDecimalsDriftedSinceInit` | Reflector decimals changed since init | `record_price_checkpoint` | "Secondary oracle changed — checkpoint rejected." |
| 26 | `RedstonePriceUnavailable` | RedStone returned no price | `record_price_checkpoint` | "Third oracle price unavailable." |
| 27 | `RedstonePriceStale` | RedStone price too old | `record_price_checkpoint` | "Third oracle price is stale." |
| 28 | `RedstoneDecimalsOutOfRange` | RedStone decimals out of range | `initialize`, `record_price_checkpoint` | "Third oracle misconfigured." |
| 29 | `RedstoneDecimalsDriftedSinceInit` | RedStone decimals changed since init | `record_price_checkpoint` | "Third oracle changed — checkpoint rejected." |
| 30 | `InvalidRedstoneConfig` | RedStone config invalid at init | `initialize` | "Invalid third oracle config." |
| 31 | `Paused` | Admin paused trading | `buy`, `sell` | "Trading is paused." |
| 32 | `InvalidRecipient` | `transfer` target is this contract | `transfer` | "Cannot send shares to the contract." |
| 33 | `InvalidCollateral` | Collateral token reports >18 decimals | `initialize` | "Unsupported collateral token." |
| 34 | `FeeIncreaseNotAllowed` | `set_fee_curve` would raise a bound | `set_fee_curve` | "Fee settings may only be lowered." |
| 35 | `StaleCheckpoint` | Checkpoint payload older than the last one | `record_price_checkpoint` | "Price checkpoint is older than the latest one." |
| 36 | `ReflectorPriceFutureDated` | Reflector price timestamped ahead of ledger time | `record_price_checkpoint` | "Secondary oracle price timestamp is invalid." |
| 37 | `RedstonePriceFutureDated` | RedStone price timestamped ahead of ledger time | `record_price_checkpoint` | "Third oracle price timestamp is invalid." |
| 38 | `NoPendingAdmin` | `accept_admin` with no pending proposal | `accept_admin` | "No admin change is pending." |

## `polaris-vault`

| Code | Variant | Meaning | Returned by | Suggested user message |
| ---: | --- | --- | --- | --- |
| 1 | `NotInitialized` | Vault not initialized | `deposit` | "Vault is not set up yet." |
| 2 | `AlreadyInitialized` | Vault already initialized | not returned by the current vault (setup runs in the constructor) | "Vault is already set up." |
| 3 | `Unauthorized` | Caller is not the admin | `withdraw`, `propose_admin`, `cancel_admin_proposal` | "Not authorized." |
| 4 | `NoPendingAdmin` | No admin change is pending | `accept_admin`, `cancel_admin_proposal` | "No admin change is pending." |
| 5 | `ProposalExpired` | Admin proposal is past its TTL | `accept_admin` | "This admin change has expired." |
| 6 | `InvalidAmount` | Deposit/withdraw amount is zero or negative | `deposit`, `withdraw` | "Enter a valid amount." |
| 7 | `InsufficientBalance` | Withdrawal exceeds the vault's recorded balance | `withdraw` | "Insufficient balance." |

## `polaris-smart-wallet`

| Code | Variant | Meaning | Returned by | Suggested user message |
| ---: | --- | --- | --- | --- |
| 1 | `NotInitialized` | Wallet not initialized | `get_public_key`, `get_origin`, `get_rp_id_hash`, `__check_auth` | "Wallet is not set up yet." |
| 2 | `AlreadyInitialized` | `init` called twice | `init` | "Wallet is already set up." |
| 3 | `ChallengeMismatch` | `clientDataJSON.challenge` is not `base64url(signature_payload)` | `__check_auth` | "Signature does not match this transaction." |
| 4 | `ClientDataJsonParseError` | `clientDataJSON` malformed, over 1024 bytes, or missing/non-string `type`, `challenge`, `origin` | `__check_auth` | "Invalid signature." |
| 5 | `OriginMismatch` | `clientDataJSON.origin` is not the pinned origin | `__check_auth` | "Signed from an unexpected site." |
| 6 | `TypeMismatch` | `clientDataJSON.type` is not `webauthn.get` | `__check_auth` | "Invalid signature." |
| 7 | `InvalidPublicKey` | Public key is not an uncompressed SEC1 point (`0x04` prefix) | `init` | "Invalid passkey." |
| 8 | `NoGuardians` | No guardian set configured | `propose_recovery` | "No recovery guardians are set up." |
| 9 | `InvalidGuardianConfig` | Guardian list empty, duplicated or threshold invalid | `set_guardians` | "Invalid guardian setup." |
| 10 | `NotAGuardian` | Approver is not a configured guardian | `propose_recovery` | "Approver is not a guardian." |
| 11 | `DuplicateApprover` | Same guardian approved twice | `propose_recovery` | "Duplicate approval." |
| 12 | `InsufficientApprovals` | Guardian approvals below threshold | `propose_recovery` | "Not enough guardian approvals." |
| 13 | `NoPendingRecovery` | No recovery is pending | `finalize_recovery` | "No recovery is pending." |
| 14 | `RecoveryNotReady` | Recovery timelock has not elapsed | `finalize_recovery` | "Recovery is not ready yet." |
| 15 | `RpIdMismatch` | `authenticator_data[0..32]` (rpIdHash) is not the pinned `sha256(rpId)` | `__check_auth` | "Signed for a different site." |
| 16 | `UserNotVerified` | Assertion flags lack UP or UV | `__check_auth` | "Please verify your identity and try again." |
| 17 | `AuthenticatorDataTooShort` | `authenticator_data` shorter than 37 bytes | `__check_auth` | "Invalid signature." |

A failed secp256r1 signature check traps the host rather than returning a
contract error, so it appears as an invocation abort, not as one of these codes.

## `polaris-smart-wallet-factory`

| Code | Variant | Meaning | Returned by | Suggested user message |
| ---: | --- | --- | --- | --- |
| 1 | `AlreadyInitialized` | Retained for ABI stability; the constructor can no longer return it | `initialize` (constructor) | "Factory is already set up." |
| 2 | `NotInitialized` | Factory not initialized | `deploy`, `get_admin` | "Factory is not set up yet." |
| 3 | `InvalidOrigin` | Origin is not `https://…` or `http://localhost…` | `initialize` (constructor) | "Invalid wallet origin." |
