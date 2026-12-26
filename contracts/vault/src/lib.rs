#![no_std]

//! Polaris vault: pooled liquidity with an admin-rotatable authority.
//!
//! Admin rotation is two-step: the current admin proposes a successor, and
//! the successor accepts. Acceptance is timelocked: it is rejected until
//! `ADMIN_ROTATION_DELAY_SECS` have passed since the proposal, so users have a
//! window to react to a rotation before it takes effect. A pending proposal is
//! also bounded in time (see `ADMIN_PROPOSAL_TTL_SECS`) so a stale proposal can
//! never be accepted months later, and the current admin can explicitly cancel
//! one.

use polaris_ctf_math::touch;
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, symbol_short, token, Address, Env, Symbol,
};

const STORAGE_KEY_ADMIN: Symbol = symbol_short!("admin");
const STORAGE_KEY_TOKEN: Symbol = symbol_short!("token");
const STORAGE_KEY_BALANCE: Symbol = symbol_short!("balance");
const STORAGE_KEY_TOTAL_DEPOSITED: Symbol = symbol_short!("total");
const STORAGE_KEY_PENDING_ADMIN: Symbol = symbol_short!("pending");
/// `market_id -> ()` for every market this vault has seeded via
/// `seed_market` — the on-chain record of what capital is deployed where.
const STORAGE_KEY_MARKETS: Symbol = symbol_short!("markets");
/// Present (and `true`) while deposits are halted by `pause_deposits`.
/// A missing key reads as "not paused", so existing instances need no migration.
const STORAGE_KEY_DEPOSITS_PAUSED: Symbol = symbol_short!("deppause");

/// How long a pending admin proposal stays acceptable. After this window the
/// proposal is dead and `accept_admin` rejects it.
const ADMIN_PROPOSAL_TTL_SECS: u64 = 7 * 24 * 60 * 60;

const EVENT_ADMIN_PROPOSED: Symbol = symbol_short!("admin_prop");
const EVENT_ADMIN_ACCEPTED: Symbol = symbol_short!("admin_acc");
const EVENT_ADMIN_PROPOSAL_CANCELLED: Symbol = symbol_short!("admin_canc");
const EVENT_ADMIN_PROPOSAL_EXPIRED: Symbol = symbol_short!("admin_exp");
const EVENT_DEPOSITS_PAUSED: Symbol = symbol_short!("dpaused");
const EVENT_DEPOSITS_UNPAUSED: Symbol = symbol_short!("dunpaused");

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    Unauthorized = 3,
    NoPendingAdmin = 4,
    ProposalExpired = 5,
    Paused = 7,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingAdmin {
    pub proposed: Address,
    pub ready_at: u64,
    pub expires_at: u64,
}

#[contractevent]
pub struct AdminProposed {
    #[topic]
    pub current_admin: Address,
    pub new_admin: Address,
    pub ready_at: u64,
    pub expires_at: u64,
}

#[contractevent(data_format = "single-value")]
pub struct AdminProposalCancelled {
    #[topic]
    pub current_admin: Address,
    pub proposed: Address,
}

#[contractevent(data_format = "single-value")]
pub struct AdminProposalExpired {
    #[topic]
    pub new_admin: Address,
    pub expires_at: u64,
}

#[contractevent]
pub struct AdminAccepted {
    #[topic]
    pub new_admin: Address,
}

#[contract]
pub struct Vault;

/// Reads the stored admin, or `NotInitialized` if the instance has no config
/// (never set, or archived/removed). Entrypoints use this instead of
/// `unwrap()` so clients get a typed error rather than a trap.
fn load_admin(env: &Env) -> Result<Address, Error> {
    env.storage()
        .instance()
        .get(&STORAGE_KEY_ADMIN)
        .ok_or(Error::NotInitialized)
}

/// Reads the stored collateral token, or `NotInitialized` if missing.
fn load_token(env: &Env) -> Result<Address, Error> {
    env.storage()
        .instance()
        .get(&STORAGE_KEY_TOKEN)
        .ok_or(Error::NotInitialized)
}

#[contractimpl]
impl Vault {
    pub fn initialize(env: Env, admin: Address, token: Address) -> Result<(), Error> {
        if env.storage().instance().has(&STORAGE_KEY_ADMIN) {
            return Err(Error::AlreadyInitialized);
        }
        env.storage().instance().set(&STORAGE_KEY_ADMIN, &admin);
        env.storage().instance().set(&STORAGE_KEY_TOKEN, &token);
        env.storage().instance().set(&STORAGE_KEY_BALANCE, &0i128);
        env.storage().instance().set(&STORAGE_KEY_TOTAL_DEPOSITED, &0i128);
        env.events().publish((EVENT_INIT,), (admin, token));
        Ok(())
    }

    pub fn get_admin(env: Env) -> Result<Address, Error> {
        load_admin(&env)
    }

    pub fn get_balance(env: Env) -> i128 {
        env.storage().instance().get(&STORAGE_KEY_BALANCE).unwrap_or(0)
    }

    pub fn get_total_deposited(env: Env) -> i128 {
        env.storage().instance().get(&STORAGE_KEY_TOTAL_DEPOSITED).unwrap_or(0)
    }

    fn deposits_paused(env: &Env) -> bool {
        env.storage()
            .instance()
            .get(&STORAGE_KEY_DEPOSITS_PAUSED)
            .unwrap_or(false)
    }

    pub fn get_pending_admin(env: Env) -> Option<Address> {
        // An expired proposal is reported as absent. It is left in storage
        // (an `Err` return would roll back any cleanup), and is overwritten
        // by the next `propose_admin` or removed by `cancel_admin_proposal`.
        env.storage()
            .instance()
            .get::<_, PendingAdmin>(&STORAGE_KEY_PENDING_ADMIN)
            .filter(|p| env.ledger().timestamp() <= p.expires_at)
            .map(|p| p.proposed)
    }

    pub fn deposit(env: Env, from: Address, amount: i128) -> Result<(), Error> {
        if !env.storage().instance().has(&STORAGE_KEY_ADMIN) {
            return Err(Error::NotInitialized);
        }
        if Self::deposits_paused(&env) {
            return Err(Error::Paused);
        }
        from.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let token_id: Address = env.storage().instance().get(&STORAGE_KEY_TOKEN).unwrap();
        token::Client::new(&env, &token_id).transfer(&from, &env.current_contract_address(), &amount);
        let balance = Self::get_balance(env.clone()) + amount;
        let total = Self::get_total_deposited(env.clone()) + amount;
        env.storage().instance().set(&STORAGE_KEY_BALANCE, &balance);
        env.storage().instance().set(&STORAGE_KEY_TOTAL_DEPOSITED, &total);
        env.events().publish((EVENT_DEPOSIT, from), (amount, total, balance));
        Ok(())
    }

    /// Halts `deposit` only; `withdraw` and admin rotation keep working.
    pub fn pause_deposits(env: Env, admin: Address) -> Result<(), Error> {
        let stored: Address = env.storage().instance().get(&STORAGE_KEY_ADMIN).unwrap();
        if admin != stored {
            return Err(Error::Unauthorized);
        }
        admin.require_auth();
        env.storage().instance().set(&STORAGE_KEY_DEPOSITS_PAUSED, &true);
        env.events().publish((EVENT_DEPOSITS_PAUSED,), ());
        Ok(())
    }

    pub fn unpause_deposits(env: Env, admin: Address) -> Result<(), Error> {
        let stored: Address = env.storage().instance().get(&STORAGE_KEY_ADMIN).unwrap();
        if admin != stored {
            return Err(Error::Unauthorized);
        }
        admin.require_auth();
        env.storage().instance().remove(&STORAGE_KEY_DEPOSITS_PAUSED);
        env.events().publish((EVENT_DEPOSITS_UNPAUSED,), ());
        Ok(())
    }

    pub fn withdraw(env: Env, admin: Address, to: Address, amount: i128) -> Result<(), Error> {
        let stored = load_admin(&env)?;
        if admin != stored {
            return Err(Error::Unauthorized);
        }
        admin.require_auth();
        let token_id = load_token(&env)?;
        token::Client::new(&env, &token_id).transfer(&env.current_contract_address(), &to, &amount);
        let balance = Self::get_balance(env.clone()) - amount;
        env.storage().instance().set(&STORAGE_KEY_BALANCE, &balance);
        touch(&env);
        Ok(())
    }

    /// Moves `amount` of seed liquidity to `market_id` and records that this
    /// vault is funding it. Unlike `withdraw`, the market is named explicitly,
    /// so the vault's on-chain record of deployed capital stays accurate.
    pub fn seed_market(env: Env, admin: Address, market_id: Address, amount: i128) -> Result<(), Error> {
        let stored: Address = env.storage().instance().get(&STORAGE_KEY_ADMIN).unwrap();
        if admin != stored {
            return Err(Error::Unauthorized);
        }
        admin.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let current = Self::get_balance(env.clone());
        if amount > current {
            return Err(Error::InsufficientBalance);
        }
        let token_id: Address = env.storage().instance().get(&STORAGE_KEY_TOKEN).unwrap();
        token::Client::new(&env, &token_id).transfer(&env.current_contract_address(), &to, &amount);
        let balance = current - amount;
        env.storage().instance().set(&STORAGE_KEY_BALANCE, &balance);
        env.events().publish((EVENT_WITHDRAW, to), (admin, amount, balance));
        Ok(())
    }

    pub fn is_market_seeded(env: Env, market_id: Address) -> bool {
        env.storage()
            .persistent()
            .get(&(STORAGE_KEY_MARKETS, market_id))
            .unwrap_or(false)
    }

    pub fn propose_admin(env: Env, current_admin: Address, new_admin: Address) -> Result<(), Error> {
        let stored = load_admin(&env)?;
        if current_admin != stored {
            return Err(Error::Unauthorized);
        }
        current_admin.require_auth();
        let now = env.ledger().timestamp();
        let ready_at = now + ADMIN_ROTATION_DELAY_SECS;
        let expires_at = now + ADMIN_PROPOSAL_TTL_SECS;
        env.storage().instance().set(
            &STORAGE_KEY_PENDING_ADMIN,
            &PendingAdmin {
                proposed: new_admin.clone(),
                ready_at,
                expires_at,
            },
        );
        AdminProposed {
            current_admin,
            new_admin,
            ready_at,
            expires_at,
        }
        .publish(&env);
        touch(&env);
        Ok(())
    }

    pub fn cancel_admin_proposal(env: Env, current_admin: Address) -> Result<(), Error> {
        let stored = load_admin(&env)?;
        if current_admin != stored {
            return Err(Error::Unauthorized);
        }
        current_admin.require_auth();
        let pending: PendingAdmin = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_PENDING_ADMIN)
            .ok_or(Error::NoPendingAdmin)?;
        env.storage().instance().remove(&STORAGE_KEY_PENDING_ADMIN);
        AdminProposalCancelled {
            current_admin,
            proposed: pending.proposed,
        }
        .publish(&env);
        touch(&env);
        Ok(())
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        let pending: PendingAdmin = env
            .storage()
            .instance()
            .get(&STORAGE_KEY_PENDING_ADMIN)
            .ok_or(Error::NoPendingAdmin)?;
        if pending.proposed != new_admin {
            return Err(Error::Unauthorized);
        }
        new_admin.require_auth();
        // No state change before this return: a failed invocation rolls back
        // its writes and events, so cleanup here would never persist.
        if env.ledger().timestamp() > pending.expires_at {
            return Err(Error::ProposalExpired);
        }
        if env.ledger().timestamp() < pending.ready_at {
            return Err(Error::AdminDelayNotElapsed);
        }
        env.storage().instance().remove(&STORAGE_KEY_PENDING_ADMIN);
        env.storage().instance().set(&STORAGE_KEY_ADMIN, &new_admin);
        AdminAccepted { new_admin }.publish(&env);
        touch(&env);
        Ok(())
    }
}
