//! Launchpad — Factory contract that deploys the 4 NFT collection types.
//!
//! # Deployment flow
//!
//! 1. Admin deploys this contract and calls `initialize`.
//! 2. Admin uploads each of the 4 collection WASMs with:
//!    `stellar contract upload --wasm <file>.wasm --network testnet`
//!    and then calls `set_wasm_hashes` with the 4 resulting 32-byte hashes.
//! 3. Any user can now call one of the four `deploy_*` functions to launch
//!    their own collection.  The factory calls `initialize` on the freshly
//!    deployed contract in the same transaction — no second call needed.
//!
//! # Deterministic addresses (clone-equivalent)
//! `env.deployer().with_current_contract(salt)` gives a deterministic address
//! from `sha256(factory_address ‖ salt)`.  Clients can pre-compute the address
//! before the transaction confirms.  Pass a different `salt` for each collection.
//!
//! # Why this is Soroban's answer to EIP-1167 clones
//! The collection WASM is stored once on the network (identified by hash).
//! Every `deploy()` call shares that same WASM — no bytecode duplication.
//! Each instance gets completely isolated storage.

use soroban_sdk::{
    contract, contractimpl, symbol_short, xdr::ToXdr, Address, Bytes, BytesN, Env, String, Vec,
};

use crate::{
    events, storage,
    types::{CollectionKind, CollectionRecord, Error},
};

// ─── Cross-contract clients ───────────────────────────────────────────────────
// We define minimal interfaces for the four collection types so the factory
// can call `initialize` on freshly deployed contracts in the same transaction.

mod iface {
    use soroban_sdk::{contractclient, Address, BytesN, Env, String};

    #[contractclient(name = "Normal721Client")]
    pub trait INormal721 {
        fn initialize(
            env: Env,
            creator: Address,
            name: String,
            symbol: String,
            max_supply: u64,
            royalty_bps: u32,
            royalty_receiver: Address,
        );
    }

    #[contractclient(name = "Normal1155Client")]
    pub trait INormal1155 {
        fn initialize(
            env: Env,
            creator: Address,
            name: String,
            royalty_bps: u32,
            royalty_receiver: Address,
        );
    }

    #[contractclient(name = "Lazy721Client")]
    #[allow(clippy::too_many_arguments)]
    pub trait ILazy721 {
        fn initialize(
            env: Env,
            creator: Address,
            creator_pubkey: BytesN<32>,
            name: String,
            symbol: String,
            max_supply: u64,
            royalty_bps: u32,
            royalty_receiver: Address,
        );
    }

    #[contractclient(name = "Lazy1155Client")]
    pub trait ILazy1155 {
        fn initialize(
            env: Env,
            creator: Address,
            creator_pubkey: BytesN<32>,
            name: String,
            royalty_bps: u32,
            royalty_receiver: Address,
        );
    }

    #[contractclient(name = "NftStakingClient")]
    pub trait INftStaking {
        fn init(
            env: Env,
            admin: Address,
            nft_address: Address,
            reward_token: Address,
            reward_rate: i128,
        );
    }

    #[contractclient(name = "RoyaltySplitterClient")]
    pub trait IRoyaltySplitter {
        fn initialize(
            env: Env,
            token: Address,
            beneficiaries: soroban_sdk::Vec<Address>,
            shares: soroban_sdk::Vec<u32>,
        );
    }
}

use iface::{
    Lazy1155Client, Lazy721Client, NftStakingClient, Normal1155Client, Normal721Client,
    RoyaltySplitterClient,
};

// ─── Salt hardening (fix #53) ─────────────────────────────────────────────────
/// Bind `raw_salt` to the caller so that two different creators can never
/// collide, and a front-runner who copies someone else's salt will end up
/// deploying to a *different* address than the victim.
///
/// `secure_salt = sha256( creator.to_xdr() ‖ raw_salt )`
fn make_secure_salt(env: &Env, creator: &Address, raw_salt: &BytesN<32>) -> BytesN<32> {
    let mut raw = Bytes::new(env);
    raw.append(&creator.to_xdr(env));
    raw.extend_from_array(&raw_salt.to_array());
    env.crypto().sha256(&raw).into()
}

#[contract]
pub struct Launchpad;

#[contractimpl]
#[allow(clippy::too_many_arguments)]
impl Launchpad {
    pub fn initialize(
        env: Env,
        admin: Address,
        platform_fee_receiver: Address,
        platform_fee: u32,
        platform_fee_token: Address,
    ) -> Result<(), Error> {
        if storage::is_initialized(&env) {
            return Err(Error::AlreadyInitialized);
        }
        admin.require_auth();
        // Flat token amount charged per deployment; cap keeps the fee sane.
        if platform_fee > 10_000 {
            return Err(Error::InvalidFee);
        }
        storage::set_initialized(&env);
        storage::set_admin(&env, &admin);
        storage::set_platform_fee(&env, &platform_fee_receiver, platform_fee);
        storage::set_platform_fee_token(&env, &platform_fee_token);
        Ok(())
    }

    // ── Admin: register WASM hashes ───────────────────────────────────────

    /// Must be called by admin after uploading the four WASMs to the network.
    ///
    /// ```bash
    /// # Upload each WASM and grab its hash:
    /// stellar contract upload --wasm normal_721.wasm --network testnet
    /// stellar contract upload --wasm normal_1155.wasm --network testnet
    /// stellar contract upload --wasm lazy_721.wasm --network testnet
    /// stellar contract upload --wasm lazy_1155.wasm --network testnet
    /// ```
    pub fn set_wasm_hashes(
        env: Env,
        wasm_normal_721: BytesN<32>,
        wasm_normal_1155: BytesN<32>,
        wasm_lazy_721: BytesN<32>,
        wasm_lazy_1155: BytesN<32>,
    ) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        storage::set_wasm_hashes(
            &env,
            &wasm_normal_721,
            &wasm_normal_1155,
            &wasm_lazy_721,
            &wasm_lazy_1155,
        );
        events::publish_wasm_hashes(
            &env,
            &wasm_normal_721,
            &wasm_normal_1155,
            &wasm_lazy_721,
            &wasm_lazy_1155,
        );
        Ok(())
    }

    // ── Deploy: Normal ERC-721 ────────────────────────────────────────────

    /// Deploy a Normal 721 collection.
    ///
    /// `salt` — any unique 32 bytes.  Tip: use sha256(creator ‖ name ‖ timestamp)
    ///          so the resulting collection address is predictable off-chain.
    pub fn deploy_normal_721(
        env: Env,
        creator: Address,
        name: String,
        symbol: String,
        max_supply: u64,
        royalty_bps: u32,
        royalty_receiver: Address,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();

        if royalty_bps > 10_000 {
            return Err(Error::InvalidRoyalty);
        }

        // Validate name is not empty
        if name.is_empty() {
            return Err(Error::EmptyName);
        }

        // Validate symbol is not empty
        if symbol.is_empty() {
            return Err(Error::EmptySymbol);
        }

        // Validate symbol is not too long (max 10)
        if symbol.len() > 10 {
            return Err(Error::SymbolTooLong);
        }

        // [FEE] Collect deployment fee using admin-set token (#442)
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        let wasm = storage::get_wasm_normal_721(&env).ok_or(Error::WasmHashNotSet)?;

        // Deploy a new contract instance that shares the Normal721 WASM.
        // Use a creator-bound salt to prevent front-running (fix #53).
        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        // Initialize the freshly deployed collection in the same tx
        Normal721Client::new(&env, &addr).initialize(
            &creator,
            &name,
            &symbol,
            &max_supply,
            &royalty_bps,
            &royalty_receiver,
        );

        storage::record_collection(&env, &creator, &addr, CollectionKind::Normal721);
        events::publish_deploy(
            &env,
            symbol_short!("n721"),
            &creator,
            &addr,
            &CollectionKind::Normal721,
        );
        Ok(addr)
    }

    // ── Deploy: Normal ERC-1155 ──────────────────────────────────────────
    pub fn deploy_normal_1155(
        env: Env,
        creator: Address,
        name: String,
        royalty_bps: u32,
        royalty_receiver: Address,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();

        if royalty_bps > 10_000 {
            return Err(Error::InvalidRoyalty);
        }

        // Validate name is not empty
        if name.is_empty() {
            return Err(Error::EmptyName);
        }

        // [FEE] Collect deployment fee (#442) — use globally-set fee token
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        let wasm = storage::get_wasm_normal_1155(&env).ok_or(Error::WasmHashNotSet)?;

        // Use a creator-bound salt to prevent front-running (fix #53).
        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        Normal1155Client::new(&env, &addr).initialize(
            &creator,
            &name,
            &royalty_bps,
            &royalty_receiver,
        );

        storage::record_collection(&env, &creator, &addr, CollectionKind::Normal1155);
        events::publish_deploy(
            &env,
            symbol_short!("n1155"),
            &creator,
            &addr,
            &CollectionKind::Normal1155,
        );
        Ok(addr)
    }

    // ── Deploy: LazyMint ERC-721 ──────────────────────────────────────────

    /// `creator_pubkey` — the raw 32-byte ed25519 public key of the creator's
    /// Stellar keypair.  Off-chain tools sign mint vouchers with the matching
    /// private key.  You can derive this from any `G...` address.
    pub fn deploy_lazy_721(
        env: Env,
        creator: Address,
        creator_pubkey: BytesN<32>,
        name: String,
        symbol: String,
        max_supply: u64,
        royalty_bps: u32,
        royalty_receiver: Address,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();

        if royalty_bps > 10_000 {
            return Err(Error::InvalidRoyalty);
        }

        // Validate name is not empty
        if name.is_empty() {
            return Err(Error::EmptyName);
        }

        // Validate symbol is not empty
        if symbol.is_empty() {
            return Err(Error::EmptySymbol);
        }

        // Validate symbol is not too long (max 10)
        if symbol.len() > 10 {
            return Err(Error::SymbolTooLong);
        }

        // [FEE] Collect deployment fee (#442) — use globally-set fee token
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        let wasm = storage::get_wasm_lazy_721(&env).ok_or(Error::WasmHashNotSet)?;

        // Use a creator-bound salt to prevent front-running (fix #53).
        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        Lazy721Client::new(&env, &addr).initialize(
            &creator,
            &creator_pubkey,
            &name,
            &symbol,
            &max_supply,
            &royalty_bps,
            &royalty_receiver,
        );

        storage::record_collection(&env, &creator, &addr, CollectionKind::LazyMint721);
        events::publish_deploy(
            &env,
            symbol_short!("l721"),
            &creator,
            &addr,
            &CollectionKind::LazyMint721,
        );
        Ok(addr)
    }

    // ── Deploy: LazyMint ERC-1155 ─────────────────────────────────────────
    pub fn deploy_lazy_1155(
        env: Env,
        creator: Address,
        creator_pubkey: BytesN<32>,
        name: String,
        royalty_bps: u32,
        royalty_receiver: Address,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();

        if royalty_bps > 10_000 {
            return Err(Error::InvalidRoyalty);
        }

        // Validate name is not empty
        if name.is_empty() {
            return Err(Error::EmptyName);
        }

        // [FEE] Collect deployment fee (#442) — use globally-set fee token
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        let wasm = storage::get_wasm_lazy_1155(&env).ok_or(Error::WasmHashNotSet)?;

        // Use a creator-bound salt to prevent front-running (fix #53).
        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        Lazy1155Client::new(&env, &addr).initialize(
            &creator,
            &creator_pubkey,
            &name,
            &royalty_bps,
            &royalty_receiver,
        );

        storage::record_collection(&env, &creator, &addr, CollectionKind::LazyMint1155);
        events::publish_deploy(
            &env,
            symbol_short!("l1155"),
            &creator,
            &addr,
            &CollectionKind::LazyMint1155,
        );
        Ok(addr)
    }

    /// Register the NftStaking WASM hash (upload off-chain first).
    pub fn set_staking_wasm_hash(env: Env, wasm_staking: BytesN<32>) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        storage::set_staking_wasm_hash(&env, &wasm_staking);
        events::publish_staking_wasm_hash(&env, &wasm_staking);
        Ok(())
    }

    /// Register the RoyaltySplitter WASM hash (upload off-chain first).
    pub fn set_royalty_splitter_wasm_hash(
        env: Env,
        wasm_splitter: BytesN<32>,
    ) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        storage::set_royalty_splitter_wasm_hash(&env, &wasm_splitter);
        events::publish_royalty_splitter_wasm_hash(&env, &wasm_splitter);
        Ok(())
    }

    /// Deploy a RoyaltySplitter clone for a creator.
    ///
    /// `salt` — unique 32 bytes per splitter; combined with creator for front-run protection.
    pub fn deploy_splitter(
        env: Env,
        creator: Address,
        token: Address,
        beneficiaries: soroban_sdk::Vec<Address>,
        shares: soroban_sdk::Vec<u32>,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();
        storage::require_approved_currency(&env, &token)?;

        // [FEE] Collect deployment fee — use globally-set fee token
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        let wasm = storage::get_royalty_splitter_wasm_hash(&env).ok_or(Error::WasmHashNotSet)?;

        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        RoyaltySplitterClient::new(&env, &addr).initialize(&token, &beneficiaries, &shares);

        events::publish_deploy_splitter(&env, &creator, &addr);
        Ok(addr)
    }

    // ── Deploy: Staking pool clone ────────────────────────────────────────

    /// Deploy a dedicated NftStaking clone for an NFT collection.
    ///
    /// `salt` — unique 32 bytes per pool; combined with creator for front-run protection.
    pub fn deploy_staking_pool(
        env: Env,
        creator: Address,
        nft_address: Address,
        reward_token: Address,
        reward_rate: i128,
        salt: BytesN<32>,
    ) -> Result<Address, Error> {
        storage::extend_instance_ttl(&env);
        creator.require_auth();
        storage::require_approved_currency(&env, &reward_token)?;

        // [FEE] Collect deployment fee (#442) — use globally-set fee token
        let (receiver, fee) = storage::get_platform_fee(&env);
        if fee > 0 {
            let fee_token =
                storage::get_platform_fee_token(&env).ok_or(Error::PlatformFeeTokenNotSet)?;
            soroban_sdk::token::TokenClient::new(&env, &fee_token).transfer(
                &creator,
                &receiver,
                &(fee as i128),
            );
        }

        if storage::staking_pool_by_nft(&env, &nft_address).is_some() {
            return Err(Error::StakingPoolAlreadyExists);
        }

        let wasm = storage::get_staking_wasm_hash(&env).ok_or(Error::WasmHashNotSet)?;

        let secure_salt = make_secure_salt(&env, &creator, &salt);
        let addr = env
            .deployer()
            .with_current_contract(secure_salt)
            .deploy(wasm);

        NftStakingClient::new(&env, &addr).init(
            &creator,
            &nft_address,
            &reward_token,
            &reward_rate,
        );

        storage::record_staking_pool(&env, &nft_address, &addr);
        events::publish_staking_deploy(&env, &creator, &nft_address, &addr);
        Ok(addr)
    }

    // ── Admin management ──────────────────────────────────────────────────

    pub fn transfer_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        new_admin.require_auth();
        let old_admin = storage::get_admin(&env).ok_or(Error::NotInitialized)?;
        storage::set_admin(&env, &new_admin);
        events::publish_admin_transfer(&env, &old_admin, &new_admin);
        Ok(())
    }

    pub fn update_platform_fee(env: Env, receiver: Address, fee: u32) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        // Flat token amount charged per deployment; cap keeps the fee sane.
        if fee > 10_000 {
            return Err(Error::InvalidFee);
        }
        storage::set_platform_fee(&env, &receiver, fee);
        events::publish_platform_fee(&env, &receiver, fee);
        Ok(())
    }

    /// Admin sets the token used for platform fee collection.
    /// Deploy functions will use this token instead of the caller-supplied currency.
    /// Validates that the token address is valid by checking it's approved as a currency.
    pub fn set_platform_fee_token(env: Env, token: Address) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        storage::require_admin(&env)?;
        // Validate the token is approved before setting it as the platform fee token
        storage::require_approved_currency(&env, &token)?;
        storage::set_platform_fee_token(&env, &token);
        events::publish_platform_fee_token(&env, &token);
        Ok(())
    }

    /// Add a token address to the approved currency whitelist.
    pub fn add_approved_currency(env: Env, currency: Address) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        let admin = storage::get_admin(&env).ok_or(Error::NotInitialized)?;
        admin.require_auth();
        storage::set_approved_currency(&env, &currency, true);
        events::publish_currency_approval(&env, &currency, true);
        Ok(())
    }

    /// Remove a token address from the approved currency whitelist.
    pub fn remove_approved_currency(env: Env, currency: Address) -> Result<(), Error> {
        storage::extend_instance_ttl(&env);
        let admin = storage::get_admin(&env).ok_or(Error::NotInitialized)?;
        admin.require_auth();
        storage::set_approved_currency(&env, &currency, false);
        events::publish_currency_approval(&env, &currency, false);
        Ok(())
    }

    /// Check whether a token address is on the approved currency whitelist.
    pub fn is_approved_currency(env: Env, currency: Address) -> bool {
        storage::is_approved_currency(&env, &currency)
    }

    // ── View functions ────────────────────────────────────────────────────

    /// All collections deployed by a specific creator.
    pub fn collections_by_creator(env: Env, creator: Address) -> Vec<CollectionRecord> {
        storage::collections_by_creator(&env, &creator)
    }

    /// Global registry of every collection ever deployed through this launchpad.
    pub fn all_collections(env: Env) -> Vec<CollectionRecord> {
        storage::all_collections(&env)
    }

    pub fn collection_count(env: Env) -> u64 {
        storage::collection_count(&env)
    }

    /// Return the configured admin, or NotInitialized before initialization.
    pub fn admin(env: Env) -> Result<Address, Error> {
        storage::get_admin(&env).ok_or(Error::NotInitialized)
    }

    pub fn platform_fee(env: Env) -> (Address, u32) {
        storage::get_platform_fee(&env)
    }

    pub fn platform_fee_token(env: Env) -> Option<Address> {
        storage::get_platform_fee_token(&env)
    }

    // ── Query API (issue: launchpad contract query API + deploy events) ───

    /// Look up a single collection record by its deployed contract address.
    /// Returns `None` if the address was not deployed through this launchpad.
    /// Callable from frontend and CLI.
    pub fn get_collection_by_id(env: Env, address: Address) -> Option<CollectionRecord> {
        storage::collection_by_address(&env, &address)
    }

    /// Paginated registry of collections deployed through this launchpad.
    /// Returns up to `limit` records starting at `start_index`.
    /// Callable from frontend and CLI.
    pub fn get_collections(env: Env, start_index: u32, limit: u32) -> Vec<CollectionRecord> {
        storage::collections_paginated(&env, start_index as u64, limit as u64)
    }

    /// Look up the staking pool clone deployed for an NFT collection address.
    pub fn get_staking_pool(env: Env, nft_address: Address) -> Option<Address> {
        storage::staking_pool_by_nft(&env, &nft_address)
    }
}
