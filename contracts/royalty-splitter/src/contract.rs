use soroban_sdk::{
    contract, contractimpl, panic_with_error, token::Client as TokenClient, Address, Env, Vec,
};

use crate::{
    events,
    storage::{
        is_initialized, load_beneficiaries, load_shares, load_token, save_beneficiaries,
        save_shares, save_token, set_initialized, LEDGER_TTL_BUMP, LEDGER_TTL_THRESHOLD,
        MAX_BENEFICIARIES,
    },
    types::SplitterError,
};

#[contract]
pub struct RoyaltySplitter;

#[contractimpl]
impl RoyaltySplitter {
    /// Lock in the token, beneficiaries, and BPS shares forever.
    /// Shares must sum to exactly 10 000. Can only be called once.
    pub fn initialize(env: Env, token: Address, beneficiaries: Vec<Address>, shares: Vec<u32>) {
        if is_initialized(&env) {
            panic_with_error!(&env, SplitterError::AlreadyInitialized);
        }
        if beneficiaries.is_empty() {
            panic_with_error!(&env, SplitterError::NoBeneficiaries);
        }
        if beneficiaries.len() > MAX_BENEFICIARIES {
            panic_with_error!(&env, SplitterError::TooManyBeneficiaries);
        }
        if beneficiaries.len() != shares.len() {
            panic_with_error!(&env, SplitterError::LengthMismatch);
        }

        for i in 0..beneficiaries.len() {
            let addr = beneficiaries.get(i).unwrap();
            for j in (i + 1)..beneficiaries.len() {
                if beneficiaries.get(j).unwrap() == addr {
                    panic_with_error!(&env, SplitterError::DuplicateBeneficiary);
                }
            }
        }

        let mut total: u32 = 0;
        for share in shares.iter() {
            if share == 0 {
                panic_with_error!(&env, SplitterError::InvalidShares);
            }
            total = total
                .checked_add(share)
                .unwrap_or_else(|| panic_with_error!(&env, SplitterError::InvalidShares));
        }
        if total != 10_000 {
            panic_with_error!(&env, SplitterError::InvalidShares);
        }

        save_token(&env, &token);
        save_beneficiaries(&env, &beneficiaries);
        save_shares(&env, &shares);
        set_initialized(&env);
        env.storage()
            .instance()
            .extend_ttl(LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    }

    /// Drain the contract's full token balance to all beneficiaries
    /// proportionally. Callable by anyone; no auth required. Any rounding
    /// remainder is assigned to the first beneficiary.
    pub fn distribute(env: Env, token_address: Address, caller: Address) {
        if !is_initialized(&env) {
            panic_with_error!(&env, SplitterError::NotInitialized);
        }

        caller.require_auth();

        env.storage()
            .instance()
            .extend_ttl(LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);

        let token = load_token(&env);
        // Validate that the provided token address matches the configured token
        if token_address != token {
            panic_with_error!(&env, SplitterError::InvalidToken);
        }

        let token_client = TokenClient::new(&env, &token);
        let contract_addr = env.current_contract_address();

        let balance = token_client.balance(&contract_addr);
        if balance <= 0 {
            return;
        }

        let beneficiaries = load_beneficiaries(&env);
        let shares = load_shares(&env);

        let mut distributed: i128 = 0;
        for (beneficiary, share) in beneficiaries.iter().zip(shares.iter()) {
            let amount = balance * (share as i128) / 10_000;
            if amount > 0 {
                token_client.transfer(&contract_addr, &beneficiary, &amount);
                distributed += amount;
            }
        }

        let remainder = balance - distributed;
        if remainder > 0 {
            let first_beneficiary = beneficiaries
                .get(0)
                .unwrap_or_else(|| panic_with_error!(&env, SplitterError::NoBeneficiaries));
            token_client.transfer(&contract_addr, &first_beneficiary, &remainder);
            distributed += remainder;
        }

        events::publish_distributed(&env, token, balance, distributed, caller);
    }

    /// Rescue/sweep non-configured tokens accidentally sent to the contract.
    /// Requires authorization from all configured beneficiaries to prevent
    /// unauthorized sweeps, and rejects the primary configured royalty token
    /// (which must be distributed via `distribute`).
    pub fn rescue_token(env: Env, token_address: Address, recipient: Address) {
        if !is_initialized(&env) {
            panic_with_error!(&env, SplitterError::NotInitialized);
        }

        env.storage()
            .instance()
            .extend_ttl(LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);

        if token_address == load_token(&env) {
            panic_with_error!(&env, SplitterError::InvalidToken);
        }

        let beneficiaries = load_beneficiaries(&env);
        for beneficiary in beneficiaries.iter() {
            beneficiary.require_auth();
        }

        let token_client = TokenClient::new(&env, &token_address);
        let contract_addr = env.current_contract_address();
        let balance = token_client.balance(&contract_addr);
        if balance <= 0 {
            return;
        }

        token_client.transfer(&contract_addr, &recipient, &balance);
        events::publish_token_rescued(&env, token_address, recipient, balance);
    }

    pub fn get_token(env: Env) -> Result<Address, SplitterError> {
        if !is_initialized(&env) {
            return Err(SplitterError::NotInitialized);
        }
        Ok(load_token(&env))
    }

    pub fn get_beneficiaries(env: Env) -> Result<Vec<Address>, SplitterError> {
        if !is_initialized(&env) {
            return Err(SplitterError::NotInitialized);
        }
        Ok(load_beneficiaries(&env))
    }

    pub fn get_shares(env: Env) -> Result<Vec<u32>, SplitterError> {
        if !is_initialized(&env) {
            return Err(SplitterError::NotInitialized);
        }
        Ok(load_shares(&env))
    }

    /// Retrieve the share percentage (in BPS) for a specific beneficiary.
    /// Returns the exact percentage allocated to the beneficiary address.
    /// Reverts with BeneficiaryNotFound if the address is not a beneficiary.
    pub fn get_share(env: Env, beneficiary: Address) -> Result<u32, SplitterError> {
        if !is_initialized(&env) {
            return Err(SplitterError::NotInitialized);
        }

        let beneficiaries = load_beneficiaries(&env);
        let shares = load_shares(&env);

        for i in 0..beneficiaries.len() {
            if beneficiaries.get(i).unwrap() == beneficiary {
                return Ok(shares.get(i).unwrap());
            }
        }

        Err(SplitterError::BeneficiaryNotFound)
    }
}
