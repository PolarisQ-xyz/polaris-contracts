# Contributing

## Dependency version decisions

### `soroban-sdk` is pinned to `26.1.0`

The workspace `Cargo.toml` pins `soroban-sdk = "26.1.0"`. The latest published
release is `30.0.0-rc.1`, so we are several majors behind. This is tracked as a
deliberate decision (see issue #57), **not** neglect.

Unlike a typical crate, `soroban-sdk` major versions generally track specific
Stellar protocol versions. Jumping to a release candidate, or skipping several
majors, is not a simple bump and could easily be wrong to do reflexively.

**Do not bump `soroban-sdk` without first resolving the open questions below.**

#### Open questions

- Which Stellar protocol version does `26.1.0` correspond to?
- Which protocol versions do the later majors (`27.x`, `28.x`, `29.x`, `30.x`)
  map to?
- Has the testnet/mainnet network this project targets moved past the protocol
  version that `26.1.0` supports?

If staying on `26.1.0` matches the current target network's protocol, that is the
correct choice and should be recorded here. If the gap has grown unintentionally,
that should be captured as a follow-up before any bump.

## Review process

Peer review and testing are how this project catches mistakes before they reach
a deployed contract. The process is adapted from Bitcoin Core's.

- Keep each PR focused on one bug, feature, or refactor.
- Run `cargo test --workspace` and make sure it passes before requesting review.
- Update the README and doc comments when documented behavior changes, and
  update `docs/storage.md` in the same PR when storage keys change.
- Fill in the PR template. Its funds-critical checklist must be completed for
  any change that touches `contracts/*/src/lib.rs` or code that moves balances,
  share accounting, or signature verification.
- Changes that touch fund-safety-critical code get a higher review bar. Reviewers
  should check them against the [funds-critical checklist](#funds-critical-changes)
  rather than only reading the diff.

Vulnerabilities must not be reported through PRs or public issues. Follow
[SECURITY.md](./SECURITY.md) instead.

## Funds-critical changes

A change is funds-critical if it touches `contracts/*/src/lib.rs`, or any code
that moves balances, share accounting, or signature verification. Before
requesting review, confirm each item in the funds-critical checklist in the PR
template, and make sure it is reflected in the PR description.

- **Solvency asserted for multi-holder flows.** The invariant
  `collateral_token.balance(contract) == contract.total_supply` must hold under
  every ordering of calls, and a test must exercise the multi-holder path.
- **Stored struct shapes unchanged.** Do not add, remove, or reorder fields in
  `#[contracttype]` structs that are already persisted on-chain. If a migration
  is unavoidable, document and test it. See [Changing storage](#changing-storage).
- **WASM rebuilt and hash table updated.** Run
  `cargo build --release --target wasm32v1-none` and update the recorded WASM
  hash table so it reflects the new build.
- **`interface/wasm` re-synced.** If a contract interface changed, run
  `scripts/sync-interface-wasm.sh` so `interface/wasm/` and its `SHA256SUMS`
  match the new build. This item is N/A if no contract interface changed.
- **WASM copied into `polaris-oracle/wasm/`.** Copy the rebuilt artifact to the
  oracle-side `wasm/` directory so both sides stay in sync.
- **Oracle-side argument changes coordinated.** Any change to the arguments the
  oracle passes or expects must be reflected on the oracle side, in the same PR
  or a linked one.
- **Regression test named after the bug.** Add a test that fails without the
  fix and passes with it, named for the bug it guards against (for example
  `test_cancelled_double_count`).

## Changing storage

Storage keys are documented in [`docs/storage.md`](./docs/storage.md), which is
the source of truth for every key, its storage class, and its TTL policy. When
you add, remove, or change a key:

- [ ] Update `docs/storage.md` in the same PR.
- [ ] Never add, remove, reorder, or rename fields on a `#[contracttype]` struct
  stored in instance or persistent storage (for example `Market`, `Config`,
  `ReflectorConfig`, `RedstoneConfig`). To add data, introduce a new storage key
  and read it with a default when absent.
- [ ] Never change the discriminant or variant set of a stored enum in a way
  that renumbers existing variants.
- [ ] Do not store `Option<CustomStruct>` inline inside a stored struct. Give it
  its own `DataKey` variant instead.
- [ ] Every write to instance or persistent storage calls
  `extend_ttl(BUMP_THRESHOLD, BUMP_TO)` on the affected key, or on the instance
  entry for instance storage.
- [ ] Note any new persistent keys in the archival and restore section of
  `docs/storage.md`.

## Error codes (append-only)

Contract errors are returned as `Error(Contract, #N)`, and the numeric values
are part of the public interface that clients and the oracle depend on. The
full table for each contract lives in [`ERRORS.md`](./ERRORS.md). Changes to
error codes follow these rules:

- **Never renumber or reuse** an existing error code, even if its variant is
  renamed or deprecated.
- **Add new variants with the next unused number** for that contract's `Error`
  enum.
- **Add the new code to `ERRORS.md`** in the same PR, with its meaning, the
  entrypoints that return it, and a suggested user message.
- Codes are per contract. The same number can mean different things in
  different contracts, so always check the table for the contract that emitted
  the error.
