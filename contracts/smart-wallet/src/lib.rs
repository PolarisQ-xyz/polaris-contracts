#![no_std]

//! Polaris smart wallet — a Soroban custom account contract authorized by a
//! WebAuthn passkey (secp256r1) instead of a classic Ed25519 keypair.
//!
//! ## Status: optional integration, reduced scope (see issue #128)
//!
//! `polaris-frontend` replaced passkey/WebAuthn auth with Freighter
//! wallet-connect, so passkey smart wallets are **no longer the sign-in path
//! for bettors**. This crate is kept as an *optional, reduced-scope*
//! integration — it is not wired into the main app's login flow and is not
//! maintained as a production account story. Owner: @polaris-maintainers.
//! Hardening issues (#9, #33, and siblings) are triaged accordingly; do not
//! hold real value here without an independent security review.
//!
//! This makes a passkey-backed contract address usable anywhere a normal
//! `Address` is expected — including as the `user` argument to the market
//! contract's `buy`/`sell`/`split`/`merge`/`transfer`/`redeem` — with no
//! browser extension, no seed phrase: the browser's platform authenticator
//! (Face ID / Touch ID / Windows Hello / a hardware key) signs directly.
//!
//! ## Credit
//!
//! The `__check_auth` verification logic (challenge binding via base64url,
//! the `sha256(authenticator_data || sha256(client_data_json))` digest
//! construction, the `Signature` shape) is adapted from
//! [leighmcculloch/soroban-webauthn](https://github.com/leighmcculloch/soroban-webauthn),
//! the reference pattern the Stellar ecosystem uses for this exact problem.
//! That repo's own README calls it "demo material only... not audited" —
//! the same caveat applies here. This is a from-scratch educational build,
//! not something to hold real value without an independent security review.
//!
//! ## How authorization works
//!
//! Soroban's account-abstraction model lets any contract stand in for a
//! signer by implementing `CustomAccountInterface::__check_auth`. When a
//! transaction includes an authorization entry for this contract's address,
//! the host calls `__check_auth` with:
//! - `signature_payload`: a 32-byte hash the host computed *itself* from the
//!   transaction's authorized invocation tree — this is what must actually
//!   have been signed. A contract can't be tricked into accepting a
//!   signature over the wrong payload because it never chooses this value.
//! - `signature`: whatever custom data the caller supplied — here, the raw
//!   WebAuthn assertion (`authenticator_data`, `client_data_json`, and the
//!   64-byte raw-r‖s ECDSA `signature`).
//!
//! WebAuthn doesn't sign `signature_payload` directly — it signs
//! `authenticator_data ‖ sha256(client_data_json)`, and `client_data_json`
//! contains a `challenge` field that the *browser* base64url-encodes from
//! whatever bytes it was asked to sign. So verification has three parts:
//! 1. Cryptographic: does `signature` verify against the wallet's stored
//!    public key for `sha256(authenticator_data ‖ sha256(client_data_json))`?
//! 2. Challenge binding: does `client_data_json.challenge` actually equal
//!    `base64url(signature_payload)` — i.e. did the passkey sign *this*
//!    transaction and not some other payload?
//! 3. Relying-party binding (`type`/`origin`, WebAuthn spec §7.2): does
//!    `client_data_json.type` equal `"webauthn.get"`, and `.origin` equal
//!    the one origin this wallet was initialized to trust? A signature
//!    cryptographically covers *whatever* ceremony produced it, for *any*
//!    origin that shares this wallet's `rpId` scope — (1) and (2) alone
//!    prove "the right key signed the right challenge," not "this ceremony
//!    was actually performed in a context the wallet owner meant to
//!    authorize a transaction from." A WebAuthn ceremony silently relayed
//!    from an untrusted page (a phishing clone, a different origin under
//!    the same `rpId` registrable domain) would pass (1) and (2) with no
//!    way to tell it apart from the real thing without this third check.
//! Skipping any of the three breaks the scheme: (1) alone accepts a valid
//! signature over an unrelated challenge; (2) alone has nothing to verify
//! against; (1)+(2) without (3) can't distinguish *where* the signing
//! ceremony actually happened.
//!
//! ## What `__check_auth` still does not constrain: *what* was authorized
//!
//! All three checks above prove the owner's passkey approved *this*
//! transaction's `signature_payload`. They say nothing about the contents of
//! that payload: `_auth_contexts` is accepted and ignored, so a single valid
//! assertion authorizes every invocation in the tree the host built — any
//! contract, any function, any amount. A malicious frontend or embedder that
//! gets the owner to approve one Face ID prompt can therefore have the wallet
//! call anything the wallet's address is allowed to call. An optional
//! allowlist / spend-cap policy enforced by iterating `auth_contexts` is
//! designed in `docs/issues/92-wallet-policy.md`; it is not implemented here.
//!
//! ## `authenticator_data.rpIdHash` (WebAuthn §7.2 step 13) — checked
//!
//! The first 32 bytes of `authenticator_data` are `rpIdHash =
//! sha256(rpId)`, the relying party the authenticator believes it is
//! signing for. §7.2 requires the verifier to compare it against
//! `sha256(expected rpId)` and reject on mismatch. This build does check
//! it: `init` pins `sha256(rp_id)` alongside the origin (the factory
//! passes it, derived from the same pinned origin), and `__check_auth`
//! rejects any assertion whose `rpIdHash` differs with `RpIdMismatch`.
//! Without it, an assertion produced for a *different* relying party that
//! happens to share this wallet's key would be accepted as long as its
//! `client_data_json` origin matched — the origin check alone is a
//! client-supplied string, while `rpIdHash` is covered by the signature
//! and set by the authenticator itself.
//!
//! ## A property this build does not implement
//!
//! Real WebAuthn deployments must track and reject replayed authenticator
//! `signCount` values (clone detection) and typically support multiple
//! registered signers per wallet with revocation. This build stores one
//! trusted origin set once at `init`, and one public key that can only be
//! replaced through social recovery (below). Lost-passkey recovery:
//! `set_guardians` (owner-only) registers an M-of-N guardian set and a delay;
//! `propose_recovery` needs M guardian auths, and `finalize_recovery` swaps
//! the key only after the delay, during which the owner's passkey can
//! `cancel_recovery`. Guardians never touch the WebAuthn path — `__check_auth`
//! is unchanged. Wallets deployed before this wasm have no guardians and no
//! recovery path; they need a new factory deployment.
//!
//! A future frontend domain change (this project has already moved domains
//! more than once) means a new factory deployment pinned to the new origin,
//! same pattern already used for this project's other no-rotation gaps (see
//! this repo's vault admin-rotation issue) — existing wallets keep running
//! their original wasm, bound to their original origin, unaffected.
//!
//! ## Accepted `clientDataJSON` shapes (and deliberate rejections)
//!
//! `client_data_json` is parsed with `serde-json-core` into a struct holding
//! only `type`, `challenge` and `origin`; every other field is ignored. The
//! test matrix in `test.rs` pins the resulting behaviour:
//! - **Accepted**: extra fields before/after the checked ones (`tokenBinding`,
//!   `topOrigin`, `crossOrigin`, …), any field order, `crossOrigin:false`,
//!   and escaped characters (`\uXXXX`, `\/`, `\"`) inside *non-checked*
//!   fields. The signature covers the exact bytes, so these are genuine
//!   vectors, not byte-edited ones.
//! - **Deliberately rejected**: malformed JSON, missing `type`/`challenge`/
//!   `origin`, and non-string values for those keys — all
//!   `ClientDataJsonParseError`. Escapes inside a *checked* field are
//!   compared after decoding, so `"https:\/\/…"` still matches the stored
//!   origin; an escape that decodes to a different value is an
//!   `OriginMismatch`/`ChallengeMismatch`/`TypeMismatch`, never a silent
//!   pass.
//! - **Known gap, not enforced here**: `crossOrigin:true` is *not* rejected
//!   by this contract — the field is not parsed, so a ceremony relayed from
//!   an iframe would pass. The frontend must refuse to submit such
//!   assertions; adding the check on-chain is tracked separately.

use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl, crypto::Hash, symbol_short, Address, Bytes, BytesN,
    Env, Symbol, Vec,
};

#[doc(hidden)]
pub mod base64_url;

#[cfg(test)]
mod test;

const STORAGE_KEY_PK: Symbol = symbol_short!("pk");
const STORAGE_KEY_ORIGIN: Symbol = symbol_short!("origin");
const STORAGE_KEY_RP_ID_HASH: Symbol = symbol_short!("rpidhash");
const STORAGE_KEY_GUARDIANS: Symbol = symbol_short!("guardians");
const STORAGE_KEY_THRESHOLD: Symbol = symbol_short!("threshold");
const STORAGE_KEY_DELAY: Symbol = symbol_short!("delay");
const STORAGE_KEY_RECOVERY: Symbol = symbol_short!("recovery");
/// Upper bound on the guardian set, so the O(n²) duplicate check and the
/// per-recovery approver loop stay cheap.
const MAX_GUARDIANS: u32 = 16;
/// Same bump window `contracts/market`/`contracts/perpetual` use — see
/// #11: unlike those two (bumped as a side effect of every trade), this
/// contract is only ever touched by `init` (once) and `__check_auth`
/// (only when its owner actually trades), so a wallet that goes dormant
/// for a long stretch needs an explicit extend, not an incidental one.
const BUMP_TO: u32 = 535_680;
const BUMP_THRESHOLD: u32 = 500_000;
/// Largest `client_data_json` accepted by `__check_auth`; must match the
/// buffer size passed to `to_buffer` below.
const MAX_CLIENT_DATA_JSON_LEN: u32 = 1024;

fn touch(env: &Env) {
    env.storage().instance().extend_ttl(BUMP_THRESHOLD, BUMP_TO);
}

#[contracterror]
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    ChallengeMismatch = 3,
    ClientDataJsonParseError = 4,
    OriginMismatch = 5,
    TypeMismatch = 6,
    InvalidPublicKey = 7,
    NoGuardians = 8,
    InvalidGuardianConfig = 9,
    NotAGuardian = 10,
    DuplicateApprover = 11,
    InsufficientApprovals = 12,
    NoPendingRecovery = 13,
    RecoveryNotReady = 14,
    /// `authenticator_data[0..32]` (the rpIdHash) differs from the
    /// `sha256(rpId)` pinned at `init` (WebAuthn §7.2 step 13).
    RpIdMismatch = 15,
    /// Flags byte lacks UP or UV (WebAuthn §7.2 steps 14–15).
    UserNotVerified = 16,
    /// `authenticator_data` is shorter than the 37-byte fixed prefix.
    AuthenticatorDataTooShort = 17,
}

/// rpIdHash (32) ‖ flags (1) ‖ signCount (4).
const AUTH_DATA_FIXED_LEN: usize = 37;
const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;

/// Copies the first `out.len()` bytes of `bytes` into `out`; `None` if
/// `bytes` is shorter than that.
fn read_prefix(bytes: &Bytes, out: &mut [u8]) -> Option<()> {
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = bytes.get(i as u32)?;
    }
    Some(())
}

#[contract]
pub struct SmartWallet;

#[contractimpl]
impl SmartWallet {
    /// One-time init with the wallet's secp256r1 public key (65-byte
    /// uncompressed SEC1 point, as returned by
    /// `crypto.subtle.exportKey('raw', ...)` on the passkey's public key)
    /// and the WebAuthn relying-party origin this wallet will ever accept
    /// a signature from (e.g. `b"https://polaris-frontend-iota.vercel.app"`).
    ///
    /// `origin` is fixed for the wallet's lifetime, same as `public_key` —
    /// see `__check_auth`'s doc comment for why this can't be a
    /// `deploy()`-time caller parameter instead.
    ///
    /// `rp_id_hash` is `sha256(rpId)` for the relying party `origin` belongs
    /// to (for `https://host[:port]`, the rpId is `host`). The factory derives
    /// it from its pinned origin. It is compared against the first 32 bytes
    /// of every assertion's `authenticator_data` (`RpIdMismatch` otherwise).
    ///
    /// The key must be an *uncompressed* SEC1 point, i.e. its first byte
    /// must be `0x04`; anything else (compressed `0x02`/`0x03`, hybrid
    /// `0x06`/`0x07`, or garbage) is rejected with `InvalidPublicKey`.
    /// Note this is a cheap prefix check only: a full on-curve check would
    /// need 256-bit modular arithmetic (field/curve constants, point
    /// addition, `y² = x³ - 3x + b mod p`) which is not available in the
    /// Soroban host API and is too expensive to hand-roll here. A key that
    /// passes this check but is not on the curve simply can never produce a
    /// valid signature, so it can only brick its own wallet — never
    /// authorize anything.
    pub fn init(
        env: Env,
        public_key: BytesN<65>,
        origin: Bytes,
        rp_id_hash: BytesN<32>,
    ) -> Result<(), Error> {
        if env.storage().instance().has(&STORAGE_KEY_PK) {
            return Err(Error::AlreadyInitialized);
        }
        if public_key.get(0) != Some(0x04) {
            return Err(Error::InvalidPublicKey);
        }
        env.storage().instance().set(&STORAGE_KEY_PK, &public_key);
        env.storage().instance().set(&STORAGE_KEY_ORIGIN, &origin);
        env.storage()
            .instance()
            .set(&STORAGE_KEY_RP_ID_HASH, &rp_id_hash);
        touch(&env);
        env.events()
            .publish((symbol_short!("init"),), (origin, public_key));
        Ok(())
    }

    pub fn get_public_key(env: Env) -> Result<BytesN<65>, Error> {
        env.storage()
            .instance()
            .get(&STORAGE_KEY_PK)
            .ok_or(Error::NotInitialized)
    }

    pub fn get_origin(env: Env) -> Result<Bytes, Error> {
        env.storage()
            .instance()
            .get(&STORAGE_KEY_ORIGIN)
            .ok_or(Error::NotInitialized)
    }

    pub fn get_rp_id_hash(env: Env) -> Result<BytesN<32>, Error> {
        env.storage()
            .instance()
            .get(&STORAGE_KEY_RP_ID_HASH)
            .ok_or(Error::NotInitialized)
    }

    /// Sets the social-recovery guardian set: `threshold` of `guardians` must
    /// approve a `propose_recovery`, and the new key only takes effect
    /// `delay_ledgers` after that proposal. Owner-only — `require_auth` on the
    /// wallet's own address goes through the passkey `__check_auth` path, so
    /// guardians can't be swapped without the passkey. Clears any pending
    /// recovery, so a proposal made under the old guardian set dies with it.
    pub fn set_guardians(
        env: Env,
        guardians: Vec<Address>,
        threshold: u32,
        delay_ledgers: u32,
    ) -> Result<(), Error> {
        env.current_contract_address().require_auth();
        if !env.storage().instance().has(&STORAGE_KEY_PK) {
            return Err(Error::NotInitialized);
        }
        let n = guardians.len();
        if n == 0 || n > MAX_GUARDIANS || threshold == 0 || threshold > n || delay_ledgers == 0 {
            return Err(Error::InvalidGuardianConfig);
        }
        for i in 0..n {
            let g = guardians.get(i).ok_or(Error::InvalidGuardianConfig)?;
            for j in (i + 1)..n {
                if guardians.get(j).ok_or(Error::InvalidGuardianConfig)? == g {
                    return Err(Error::InvalidGuardianConfig);
                }
            }
        }
        env.storage().instance().set(&STORAGE_KEY_GUARDIANS, &guardians);
        env.storage().instance().set(&STORAGE_KEY_THRESHOLD, &threshold);
        env.storage().instance().set(&STORAGE_KEY_DELAY, &delay_ledgers);
        env.storage().instance().remove(&STORAGE_KEY_RECOVERY);
        touch(&env);
        Ok(())
    }

    /// Starts a recovery to `new_public_key`. Needs `threshold` distinct
    /// guardians to authorize this invocation (each via `require_auth`).
    /// Replaces any pending proposal. Anyone may submit it; the guardians'
    /// auth entries are what matter. Takes effect via `finalize_recovery`
    /// after the delay, during which the owner's passkey can `cancel_recovery`.
    pub fn propose_recovery(
        env: Env,
        new_public_key: BytesN<65>,
        approvers: Vec<Address>,
    ) -> Result<(), Error> {
        if new_public_key.get(0) != Some(0x04) {
            return Err(Error::InvalidPublicKey);
        }
        let guardians: Vec<Address> = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_GUARDIANS)
            .ok_or(Error::NoGuardians)?;
        let threshold: u32 = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_THRESHOLD)
            .ok_or(Error::NoGuardians)?;
        let delay: u32 = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_DELAY)
            .ok_or(Error::NoGuardians)?;

        // Validate membership and uniqueness before any `require_auth`, so a
        // bad approver list fails with a typed error rather than a host trap.
        let m = approvers.len();
        for i in 0..m {
            let a = approvers.get(i).ok_or(Error::NotAGuardian)?;
            let mut is_guardian = false;
            for g in guardians.iter() {
                if g == a {
                    is_guardian = true;
                    break;
                }
            }
            if !is_guardian {
                return Err(Error::NotAGuardian);
            }
            for j in (i + 1)..m {
                if approvers.get(j).ok_or(Error::NotAGuardian)? == a {
                    return Err(Error::DuplicateApprover);
                }
            }
        }
        if m < threshold {
            return Err(Error::InsufficientApprovals);
        }
        for a in approvers.iter() {
            a.require_auth();
        }

        let pending = PendingRecovery {
            public_key: new_public_key,
            ready_ledger: env.ledger().sequence().saturating_add(delay),
        };
        env.storage().instance().set(&STORAGE_KEY_RECOVERY, &pending);
        touch(&env);
        env.events()
            .publish((symbol_short!("rec_prop"),), pending.ready_ledger);
        Ok(())
    }

    /// Owner-only: drops a pending recovery during its delay window.
    pub fn cancel_recovery(env: Env) -> Result<(), Error> {
        env.current_contract_address().require_auth();
        env.storage().instance().remove(&STORAGE_KEY_RECOVERY);
        touch(&env);
        Ok(())
    }

    /// Permissionless once the delay has elapsed: installs the proposed key.
    /// Safe to leave open because the guardians already authorized the
    /// proposal and the owner had the full delay to cancel it.
    pub fn finalize_recovery(env: Env) -> Result<(), Error> {
        let pending: PendingRecovery = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_RECOVERY)
            .ok_or(Error::NoPendingRecovery)?;
        if env.ledger().sequence() < pending.ready_ledger {
            return Err(Error::RecoveryNotReady);
        }
        env.storage()
            .instance()
            .set(&STORAGE_KEY_PK, &pending.public_key);
        env.storage().instance().remove(&STORAGE_KEY_RECOVERY);
        touch(&env);
        env.events()
            .publish((symbol_short!("rec_done"),), pending.public_key);
        Ok(())
    }
}

/// A recovery proposal waiting out its delay. Stored under `recovery`.
#[derive(Clone)]
#[soroban_sdk::contracttype]
pub struct PendingRecovery {
    pub public_key: BytesN<65>,
    pub ready_ledger: u32,
}

/// The WebAuthn assertion, passed by the caller as this account's
/// authorization "signature". `signature` is the raw 64-byte r‖s ECDSA
/// signature. Browsers return DER by default, and DER-decoded (r, s) is not
/// guaranteed low-S — Soroban's `secp256r1_verify` traps on a high-S
/// signature (regression-tested by
/// `test.rs::high_s_variant_of_a_valid_signature_rejected`, which shows the
/// same bytes passing with low-S and being rejected once `s` is replaced
/// with `n - s`). The frontend must convert DER to raw r‖s
/// *and* normalize to low-S before submitting; see
/// `polaris-frontend`'s `lib/webauthn.ts`.
///
/// `client_data_json` must be at most 1024 bytes: it is decoded into a
/// fixed 1024-byte buffer, and a longer payload is rejected with
/// `Error::ClientDataJsonParseError` rather than trapping.
#[derive(Clone)]
#[soroban_sdk::contracttype]
pub struct Signature {
    pub authenticator_data: Bytes,
    pub client_data_json: Bytes,
    pub signature: BytesN<64>,
}

#[derive(serde::Deserialize)]
struct ClientDataJson<'a> {
    #[serde(rename = "type")]
    type_: &'a str,
    challenge: &'a str,
    origin: &'a str,
}

#[contractimpl]
impl CustomAccountInterface for SmartWallet {
    type Signature = Signature;
    type Error = Error;

    /// Verifies a WebAuthn `webauthn.get` assertion against the key, origin
    /// and rpId pinned at `init`. Checks run cheapest-first and all typed
    /// checks run before the signature, so every rejection except a bad
    /// signature is deterministic. `_auth_contexts` is ignored (see the
    /// module doc: no per-call policy is enforced yet).
    fn __check_auth(
        env: Env,
        signature_payload: Hash<32>,
        signature: Signature,
        _auth_contexts: Vec<Context>,
    ) -> Result<(), Error> {
        touch(&env);
        let public_key: BytesN<65> = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_PK)
            .ok_or(Error::NotInitialized)?;
        let origin: Bytes = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_ORIGIN)
            .ok_or(Error::NotInitialized)?;
        let rp_id_hash: BytesN<32> = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_RP_ID_HASH)
            .ok_or(Error::NotInitialized)?;

        // authenticator_data: rpIdHash(32) ‖ flags(1) ‖ signCount(4).
        let mut auth_head = [0u8; AUTH_DATA_FIXED_LEN];
        read_prefix(&signature.authenticator_data, &mut auth_head)
            .ok_or(Error::AuthenticatorDataTooShort)?;
        if auth_head[..32] != rp_id_hash.to_array()[..] {
            return Err(Error::RpIdMismatch);
        }
        let flags = auth_head[32];
        if flags & FLAG_UP == 0 || flags & FLAG_UV == 0 {
            return Err(Error::UserNotVerified);
        }

        // client_data_json: parse, then check type / challenge / origin.
        let cdj_len = signature.client_data_json.len();
        if cdj_len > MAX_CLIENT_DATA_JSON_LEN {
            return Err(Error::ClientDataJsonParseError);
        }
        let mut cdj_buf = [0u8; MAX_CLIENT_DATA_JSON_LEN as usize];
        let cdj = &mut cdj_buf[..cdj_len as usize];
        read_prefix(&signature.client_data_json, cdj).ok_or(Error::ClientDataJsonParseError)?;
        let (client_data, _) = serde_json_core::from_slice::<ClientDataJson>(cdj)
            .map_err(|_| Error::ClientDataJsonParseError)?;
        if client_data.type_ != "webauthn.get" {
            return Err(Error::TypeMismatch);
        }
        let mut expected_challenge = [0u8; base64_url::encoded_len(32)];
        base64_url::encode(&mut expected_challenge, &signature_payload.to_array());
        if client_data.challenge.as_bytes() != &expected_challenge[..] {
            return Err(Error::ChallengeMismatch);
        }
        if Bytes::from_slice(&env, client_data.origin.as_bytes()) != origin {
            return Err(Error::OriginMismatch);
        }

        // WebAuthn signs authenticator_data ‖ sha256(client_data_json).
        let cdj_hash = env.crypto().sha256(&signature.client_data_json);
        let mut signed = signature.authenticator_data.clone();
        signed.append(&Bytes::from_array(&env, &cdj_hash.to_array()));
        let digest = env.crypto().sha256(&signed);
        env.crypto()
            .secp256r1_verify(&public_key, &digest, &signature.signature);
        Ok(())
    }
}
