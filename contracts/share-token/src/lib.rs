#![no_std]

//! Polaris share token: one SEP-41-shaped token per market per side
//! (YES or NO). Only the configured minter (the market contract) may mint.
//! Holders can `transfer`/`approve`/`transfer_from`/`burn`.
//!
//! NOT yet wired into `polaris-market`; see `docs/adr-sep41-shares.md`.

use soroban_sdk::{contract, contracterror, contractimpl, contracttype, Address, Env, String};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    InvalidAmount = 3,
    InsufficientBalance = 4,
    InsufficientAllowance = 5,
    AllowanceExpired = 6,
}

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Minter,
    Name,
    Symbol,
    Balance(Address),
    Allowance(Address, Address),
}

#[contracttype]
#[derive(Clone)]
struct AllowanceValue {
    amount: i128,
    expiration_ledger: u32,
}

fn balance_of(env: &Env, a: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::Balance(a.clone()))
        .unwrap_or(0)
}

fn set_balance(env: &Env, a: &Address, v: i128) {
    env.storage().persistent().set(&DataKey::Balance(a.clone()), &v);
}

fn move_balance(env: &Env, from: &Address, to: &Address, amount: i128) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::InvalidAmount);
    }
    let fb = balance_of(env, from);
    if fb < amount {
        return Err(Error::InsufficientBalance);
    }
    set_balance(env, from, fb - amount);
    let tb = balance_of(env, to);
    set_balance(env, to, tb + amount);
    Ok(())
}

fn read_allowance(env: &Env, from: &Address, spender: &Address) -> AllowanceValue {
    let v: Option<AllowanceValue> = env
        .storage()
        .persistent()
        .get(&DataKey::Allowance(from.clone(), spender.clone()));
    match v {
        Some(a) if a.expiration_ledger >= env.ledger().sequence() => a,
        _ => AllowanceValue {
            amount: 0,
            expiration_ledger: 0,
        },
    }
}

fn spend_allowance(env: &Env, from: &Address, spender: &Address, amount: i128) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::InvalidAmount);
    }
    let a = read_allowance(env, from, spender);
    if a.amount < amount {
        return Err(Error::InsufficientAllowance);
    }
    env.storage().persistent().set(
        &DataKey::Allowance(from.clone(), spender.clone()),
        &AllowanceValue {
            amount: a.amount - amount,
            expiration_ledger: a.expiration_ledger,
        },
    );
    Ok(())
}

#[contract]
pub struct ShareToken;

#[contractimpl]
impl ShareToken {
    pub fn initialize(env: Env, minter: Address, name: String, symbol: String) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Minter) {
            return Err(Error::AlreadyInitialized);
        }
        env.storage().instance().set(&DataKey::Minter, &minter);
        env.storage().instance().set(&DataKey::Name, &name);
        env.storage().instance().set(&DataKey::Symbol, &symbol);
        Ok(())
    }

    /// Mint `amount` to `to`. Only the minter (the market) may call this.
    pub fn mint(env: Env, to: Address, amount: i128) -> Result<(), Error> {
        let minter: Address = env
            .storage()
            .instance()
            .get(&DataKey::Minter)
            .ok_or(Error::NotInitialized)?;
        minter.require_auth();
        if amount < 0 {
            return Err(Error::InvalidAmount);
        }
        let b = balance_of(&env, &to);
        set_balance(&env, &to, b + amount);
        Ok(())
    }

    pub fn balance(env: Env, id: Address) -> i128 {
        balance_of(&env, &id)
    }

    pub fn allowance(env: Env, from: Address, spender: Address) -> i128 {
        read_allowance(&env, &from, &spender).amount
    }

    pub fn approve(
        env: Env,
        from: Address,
        spender: Address,
        amount: i128,
        expiration_ledger: u32,
    ) -> Result<(), Error> {
        from.require_auth();
        if amount < 0 {
            return Err(Error::InvalidAmount);
        }
        if amount > 0 && expiration_ledger < env.ledger().sequence() {
            return Err(Error::AllowanceExpired);
        }
        env.storage().persistent().set(
            &DataKey::Allowance(from, spender),
            &AllowanceValue {
                amount,
                expiration_ledger,
            },
        );
        Ok(())
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) -> Result<(), Error> {
        from.require_auth();
        move_balance(&env, &from, &to, amount)
    }

    pub fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) -> Result<(), Error> {
        spender.require_auth();
        spend_allowance(&env, &from, &spender, amount)?;
        move_balance(&env, &from, &to, amount)
    }

    pub fn burn(env: Env, from: Address, amount: i128) -> Result<(), Error> {
        from.require_auth();
        if amount < 0 {
            return Err(Error::InvalidAmount);
        }
        let b = balance_of(&env, &from);
        if b < amount {
            return Err(Error::InsufficientBalance);
        }
        set_balance(&env, &from, b - amount);
        Ok(())
    }

    pub fn burn_from(env: Env, spender: Address, from: Address, amount: i128) -> Result<(), Error> {
        spender.require_auth();
        spend_allowance(&env, &from, &spender, amount)?;
        let b = balance_of(&env, &from);
        if b < amount {
            return Err(Error::InsufficientBalance);
        }
        set_balance(&env, &from, b - amount);
        Ok(())
    }

    pub fn decimals(_env: Env) -> u32 {
        7
    }

    pub fn name(env: Env) -> String {
        env.storage().instance().get(&DataKey::Name).unwrap()
    }

    pub fn symbol(env: Env) -> String {
        env.storage().instance().get(&DataKey::Symbol).unwrap()
    }
}

#[cfg(test)]
mod test;
