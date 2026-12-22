#![allow(clippy::too_many_arguments)]

use soroban_sdk::{contract, contractclient, contractimpl, token, Address, Env, Symbol};

use crate::events;
use crate::interest::{self, accrued_interest_usd};
use crate::oracle;
use crate::settlement::settle;
use crate::storage::{
    extend_instance_ttl, get_config, get_currency_symbol, get_listing, get_pending_admin,
    get_position, has_config, is_currency_whitelisted, next_listing_id, next_position_id,
    remove_currency_symbol, remove_listing, remove_pending_admin, set_config, set_currency_symbol,
    set_listing, set_pending_admin, set_position,
};
use crate::types::{Listing, ListingStatus, PlatformConfig, Position, PositionStatus};

#[contractclient(name = "NftClient")]
pub trait Erc721 {
    fn transfer(env: Env, from: Address, to: Address, token_id: u64);
}

#[contract]
pub struct LendingContract;

// ── Private helpers ───────────────────────────────────────────────────────────

/// Validate the four bps bound parameters that are shared by `initialize()`,
/// `admin_update_bounds()`, and any future setter that touches these fields.
///
/// Invariants enforced (all panic with descriptive messages on violation):
///   1. min_buffer_bps < max_buffer_bps
///   2. min_liq_threshold_bps < max_liq_threshold_bps
///   3. max_liq_threshold_bps < min_buffer_bps   (threshold ceiling below buffer floor)
fn validate_bounds(
    min_buffer_bps: u32,
    max_buffer_bps: u32,
    min_liq_threshold_bps: u32,
    max_liq_threshold_bps: u32,
) {
    if min_buffer_bps >= max_buffer_bps {
        panic!("Invalid buffer bounds: min_buffer_bps must be less than max_buffer_bps");
    }
    if min_liq_threshold_bps >= max_liq_threshold_bps {
        panic!("Invalid liquidation threshold bounds: min_liq_threshold_bps must be less than max_liq_threshold_bps");
    }
    if max_liq_threshold_bps >= min_buffer_bps {
        panic!("Invalid bounds: max_liq_threshold_bps must be less than min_buffer_bps");
    }
}

/// Validate the platform / liquidator fee basis points shared by `initialize()`
/// and `admin_set_fees()`.
///
/// Invariants enforced (all panic with descriptive messages on violation):
///   1. Each fee must not exceed 10_000 bps (100%).
///   2. Combined fees must be strictly less than 10_000 bps.
///
/// Uses `checked_add` so `u32` overflow panics instead of silently saturating.
fn validate_fees(platform_fee_bps: u32, liquidator_fee_bps: u32) {
    let total = platform_fee_bps
        .checked_add(liquidator_fee_bps)
        .unwrap_or_else(|| panic!("Invalid fees: fee addition overflow"));
    if platform_fee_bps > 10_000 {
        panic!("Invalid fees: platform_fee_bps must not exceed 10000");
    }
    if liquidator_fee_bps > 10_000 {
        panic!("Invalid fees: liquidator_fee_bps must not exceed 10000");
    }
    if total >= 10_000 {
        panic!("Invalid fees: combined fees must be less than 10000");
    }
}

#[contractimpl]
impl LendingContract {
    // ── Config / Init ─────────────────────────────────────────────────────────

    /// One-time initializer. Must be called once immediately after deployment.
    /// Panics if the contract has already been configured.
    #[allow(clippy::too_many_arguments)]
    pub fn initialize(
        env: Env,
        admin: Address,
        fee_receiver: Address,
        oracle_address: Address,
        platform_fee_bps: u32,
        liquidator_fee_bps: u32,
        min_buffer_bps: u32,
        max_buffer_bps: u32,
        min_liq_threshold_bps: u32,
        max_liq_threshold_bps: u32,
        max_price_staleness_secs: u64,
    ) {
        if has_config(&env) {
            panic!("Already initialized");
        }

        admin.require_auth();

        validate_bounds(
            min_buffer_bps,
            max_buffer_bps,
            min_liq_threshold_bps,
            max_liq_threshold_bps,
        );

        validate_fees(platform_fee_bps, liquidator_fee_bps);
        oracle::validate_staleness_window(max_price_staleness_secs);

        let config = PlatformConfig {
            admin,
            fee_receiver,
            platform_fee_bps,
            liquidator_fee_bps,
            min_buffer_bps,
            max_buffer_bps,
            min_liq_threshold_bps,
            max_liq_threshold_bps,
            oracle_address,
            max_price_staleness_secs,
        };

        set_config(&env, &config);
    }

    // ── Admin parameter updates ───────────────────────────────────────────────

    /// Admin-only: update the four collateral-buffer / liquidation-threshold bps
    /// bounds. Applies the same invariants as `initialize()`.
    pub fn admin_update_bounds(
        env: Env,
        min_buffer_bps: u32,
        max_buffer_bps: u32,
        min_liq_threshold_bps: u32,
        max_liq_threshold_bps: u32,
    ) {
        let mut config = get_config(&env);
        config.admin.require_auth();

        validate_bounds(
            min_buffer_bps,
            max_buffer_bps,
            min_liq_threshold_bps,
            max_liq_threshold_bps,
        );

        config.min_buffer_bps = min_buffer_bps;
        config.max_buffer_bps = max_buffer_bps;
        config.min_liq_threshold_bps = min_liq_threshold_bps;
        config.max_liq_threshold_bps = max_liq_threshold_bps;

        set_config(&env, &config);
    }

    /// Admin-only: update the platform and liquidator fee basis points.
    pub fn admin_set_fees(env: Env, platform_fee_bps: u32, liquidator_fee_bps: u32) {
        let mut config = get_config(&env);
        config.admin.require_auth();

        validate_fees(platform_fee_bps, liquidator_fee_bps);

        config.platform_fee_bps = platform_fee_bps;
        config.liquidator_fee_bps = liquidator_fee_bps;

        set_config(&env, &config);
    }

    /// Admin-only: approve a token as valid collateral, mapped to its Reflector asset symbol.
    pub fn whitelist_currency(env: Env, currency: Address, reflector_asset: Symbol) {
        extend_instance_ttl(&env);

        let config = get_config(&env);
        config.admin.require_auth();

        // Oracle prices and settlement math assume 7-decimal fixed-point token
        // units. Reject tokens with any other precision instead of mispricing them.
        oracle::require_supported_decimals(&env, &currency);

        if is_currency_whitelisted(&env, &currency)
            && get_currency_symbol(&env, &currency) == reflector_asset
        {
            return;
        }

        set_currency_symbol(&env, &currency, &reflector_asset);
    }

    /// Admin-only: remove a currency from the collateral whitelist.
    /// Existing positions using this currency can still be returned or liquidated.
    pub fn admin_remove_currency(env: Env, currency: Address) {
        extend_instance_ttl(&env);

        let config = crate::storage::get_config(&env);
        config.admin.require_auth();

        if !crate::storage::is_currency_whitelisted(&env, &currency) {
            panic!("Currency is not whitelisted");
        }

        remove_currency_symbol(&env, &currency);
    }

    /// Admin-only: rotate the Reflector oracle contract address.
    pub fn admin_set_oracle(env: Env, oracle_address: Address) {
        let mut config = crate::storage::get_config(&env);
        config.admin.require_auth();

        config.oracle_address = oracle_address;
        set_config(&env, &config);
    }

    /// Admin-only: update the platform fee receiver address.
    pub fn admin_set_fee_receiver(env: Env, fee_receiver: Address) {
        let mut config = crate::storage::get_config(&env);
        config.admin.require_auth();

        config.fee_receiver = fee_receiver;
        set_config(&env, &config);
    }

    /// Admin-only: update the maximum allowed oracle price staleness window (in seconds).
    pub fn admin_set_staleness_window(env: Env, max_price_staleness_secs: u64) {
        let mut config = crate::storage::get_config(&env);
        config.admin.require_auth();

        oracle::validate_staleness_window(max_price_staleness_secs);

        config.max_price_staleness_secs = max_price_staleness_secs;
        set_config(&env, &config);
    }

    /// Admin-only (step 1 of 2): nominate a new admin address.
    /// The nominee must call `accept_admin()` to complete the transfer.
    pub fn transfer_admin(env: Env, new_admin: Address) {
        let config = crate::storage::get_config(&env);
        config.admin.require_auth();

        set_pending_admin(&env, &new_admin);
    }

    /// Step 2 of 2: pending admin accepts the admin role.
    pub fn accept_admin(env: Env) {
        let pending = get_pending_admin(&env).unwrap_or_else(|| panic!("No pending admin"));
        pending.require_auth();

        let mut config = crate::storage::get_config(&env);
        config.admin = pending;
        set_config(&env, &config);
        remove_pending_admin(&env);
    }

    // ── Listings ──────────────────────────────────────────────────────────────

    pub fn create_listing(
        env: Env,
        lender: Address,
        nft_contract: Address,
        token_id: u128,
        declared_price_usd: i128,
        interest_schedule_bps: soroban_sdk::Vec<u32>,
        max_duration_days: u32,
        min_collateral_buffer_bps: u32,
        liquidation_threshold_bps: u32,
    ) -> u64 {
        lender.require_auth();

        if token_id > u64::MAX as u128 {
            panic!("token_id exceeds ERC-721 range");
        }
        if declared_price_usd <= 0 {
            panic!("declared_price_usd must be greater than zero");
        }
        if interest_schedule_bps.is_empty() {
            panic!("interest_schedule_bps must not be empty");
        }
        if max_duration_days == 0 {
            panic!("max_duration_days must be greater than zero");
        }
        if max_duration_days > interest::MAX_DURATION_DAYS {
            panic!("max_duration_days exceeds maximum allowed");
        }
        for i in 0..interest_schedule_bps.len() {
            let rate = interest_schedule_bps.get(i).unwrap();
            if rate > interest::MAX_MONTHLY_INTEREST_BPS {
                panic!("interest_schedule_bps entry exceeds maximum allowed");
            }
        }
        // Reject durations that would overflow when converted to seconds.
        let _ = (max_duration_days as u64)
            .checked_mul(86_400)
            .unwrap_or_else(|| panic!("max_duration_secs overflow"));

        let config = get_config(&env);
        if min_collateral_buffer_bps < config.min_buffer_bps
            || min_collateral_buffer_bps > config.max_buffer_bps
        {
            panic!("min_collateral_buffer_bps is outside configured bounds");
        }
        if liquidation_threshold_bps < config.min_liq_threshold_bps
            || liquidation_threshold_bps > config.max_liq_threshold_bps
        {
            panic!("liquidation_threshold_bps is outside configured bounds");
        }

        let nft_client = NftClient::new(&env, &nft_contract);
        nft_client.transfer(&lender, &env.current_contract_address(), &(token_id as u64));

        let listing_id = next_listing_id(&env);
        let listing = Listing {
            id: listing_id,
            lender: lender.clone(),
            nft_contract: nft_contract.clone(),
            token_id,
            declared_price_usd,
            interest_schedule_bps,
            max_duration_days,
            min_collateral_buffer_bps,
            liquidation_threshold_bps,
            status: ListingStatus::Open,
            created_at: env.ledger().timestamp(),
        };
        set_listing(&env, listing_id, &listing);
        events::emit_listing_created(
            &env,
            listing_id,
            lender,
            nft_contract,
            token_id,
            declared_price_usd,
        );
        listing_id
    }

    pub fn cancel_listing(env: Env, listing_id: u64) {
        extend_instance_ttl(&env);
        let listing = get_listing(&env, listing_id);

        listing.lender.require_auth();

        if listing.status != ListingStatus::Open {
            panic!("Listing is not Open");
        }

        // Return NFT to lender
        let nft_client = NftClient::new(&env, &listing.nft_contract);
        nft_client.transfer(
            &env.current_contract_address(),
            &listing.lender,
            &(listing.token_id as u64),
        );

        remove_listing(&env, listing_id);

        events::emit_listing_cancelled(&env, listing_id, listing.lender.clone());
    }

    // ── Borrow ────────────────────────────────────────────────────────────────

    pub fn borrow(
        env: Env,
        listing_id: u64,
        borrower: Address,
        collateral_currency: Address,
        collateral_amount: i128,
    ) -> u64 {
        borrower.require_auth();

        let listing = get_listing(&env, listing_id);

        if listing.status != ListingStatus::Open {
            panic!("Listing is not Open");
        }

        if listing.max_duration_days == 0 {
            panic!("max_duration_days must be greater than zero");
        }

        if !is_currency_whitelisted(&env, &collateral_currency) {
            panic!("Collateral currency not whitelisted");
        }
        // Defence in depth for currencies whitelisted before decimals were
        // enforced in `whitelist_currency`.
        oracle::require_supported_decimals(&env, &collateral_currency);

        let config = get_config(&env);
        let oracle_price = oracle::get_price_with_staleness(
            &env,
            &config.oracle_address,
            &collateral_currency,
            config.max_price_staleness_secs,
        );

        let collateral_value_usd = oracle::collateral_to_usd(collateral_amount, oracle_price);

        let required_collateral =
            (listing.declared_price_usd * (listing.min_collateral_buffer_bps as i128)) / 10_000;

        if collateral_value_usd < required_collateral {
            panic!("Under-collateralized");
        }

        // Transfer collateral from borrower to contract
        let collateral_client = token::Client::new(&env, &collateral_currency);
        collateral_client.transfer(
            &borrower,
            env.current_contract_address(),
            &collateral_amount,
        );

        // Transfer NFT from contract to borrower
        let nft_client = NftClient::new(&env, &listing.nft_contract);
        nft_client.transfer(
            &env.current_contract_address(),
            &borrower,
            &(listing.token_id as u64),
        );

        // Listing is consumed by the borrow — delete it directly (no redundant Filled write).
        remove_listing(&env, listing_id);

        let position_id = next_position_id(&env);
        let max_duration_secs = (listing.max_duration_days as u64)
            .checked_mul(86_400)
            .unwrap_or_else(|| panic!("max_duration_secs overflow"));
        let position = Position {
            id: position_id,
            listing_id,
            lender: listing.lender.clone(),
            borrower: borrower.clone(),
            nft_contract: listing.nft_contract.clone(),
            token_id: listing.token_id,
            declared_price_usd: listing.declared_price_usd,
            collateral_currency: collateral_currency.clone(),
            collateral_amount,
            interest_schedule_bps: listing.interest_schedule_bps.clone(),
            liquidation_threshold_bps: listing.liquidation_threshold_bps,
            start_time: env.ledger().timestamp(),
            max_duration_secs,
            status: PositionStatus::Active,
        };

        set_position(&env, position_id, &position);

        events::emit_position_opened(
            &env,
            position_id,
            listing_id,
            borrower.clone(),
            collateral_amount,
        );

        position_id
    }

    /// Borrower voluntarily closes their position before term expiry.
    pub fn return_nft(env: Env, position_id: u64) {
        extend_instance_ttl(&env);
        let mut position = get_position(&env, position_id);

        position.borrower.require_auth();

        if position.status != PositionStatus::Active {
            panic!("Position is not Active");
        }

        let now = env.ledger().timestamp();
        let deadline = position
            .start_time
            .checked_add(position.max_duration_secs)
            .unwrap_or_else(|| panic!("loan deadline overflow"));
        if now > deadline {
            panic!("Loan term has expired; use liquidate()");
        }

        // Transfer NFT from borrower back to contract, then to lender.
        let contract_address = env.current_contract_address();
        let nft_client = NftClient::new(&env, &position.nft_contract);
        nft_client.transfer(
            &position.borrower,
            &contract_address,
            &(position.token_id as u64),
        );
        nft_client.transfer(
            &contract_address,
            &position.lender,
            &(position.token_id as u64),
        );

        // Settle collateral waterfall (no liquidator on voluntary return).
        let config = get_config(&env);
        let result = settle(&env, &position, None, &config);

        position.status = PositionStatus::Returned;
        set_position(&env, position_id, &position);

        // Emit token-unit payouts for consistency with PositionLiquidatedData.
        events::emit_position_returned(
            &env,
            position_id,
            result.lender_payout,
            result.platform_payout,
            result.borrower_rem,
        );
    }

    /// Borrower tops up the collateral on an Active position to improve its
    /// health factor and avoid liquidation without closing the position.
    pub fn add_collateral(env: Env, position_id: u64, amount: i128) {
        extend_instance_ttl(&env);
        let mut position = get_position(&env, position_id);
        position.borrower.require_auth();

        if position.status != PositionStatus::Active {
            panic!("Position is not Active");
        }

        if amount <= 0 {
            panic!("Amount must be greater than zero");
        }

        let new_total = position
            .collateral_amount
            .checked_add(amount)
            .unwrap_or_else(|| panic!("Collateral amount overflow"));

        let contract_address = env.current_contract_address();
        let collateral_client = token::Client::new(&env, &position.collateral_currency);
        collateral_client.transfer(&position.borrower, &contract_address, &amount);
        position.collateral_amount = new_total;
        set_position(&env, position_id, &position);

        events::emit_collateral_added(
            &env,
            position_id,
            position.borrower.clone(),
            amount,
            position.collateral_amount,
        );
    }

    /// Permissionless settlement for unhealthy or expired positions.
    pub fn liquidate(env: Env, position_id: u64, liquidator: Address) {
        extend_instance_ttl(&env);
        liquidator.require_auth();

        let mut position = get_position(&env, position_id);

        if position.status != PositionStatus::Active {
            panic!("Position is not Active");
        }

        let now = env.ledger().timestamp();
        let config = get_config(&env);

        let deadline = position
            .start_time
            .checked_add(position.max_duration_secs)
            .unwrap_or(u64::MAX);
        let is_expired = now > deadline;

        let is_unhealthy = if !is_expired {
            let oracle_price = oracle::get_price_with_staleness(
                &env,
                &config.oracle_address,
                &position.collateral_currency,
                config.max_price_staleness_secs,
            );

            let collateral_value_usd =
                oracle::collateral_to_usd(position.collateral_amount, oracle_price);

            let accrued = accrued_interest_usd(&position, now);
            let owed_usd = position.declared_price_usd + accrued;

            let health_factor_bps = if owed_usd > 0 {
                collateral_value_usd * 10_000 / owed_usd
            } else {
                10_000
            };

            health_factor_bps <= (position.liquidation_threshold_bps as i128)
        } else {
            false
        };

        if !is_expired && !is_unhealthy {
            panic!("Position is healthy; cannot liquidate");
        }

        let result = settle(&env, &position, Some(liquidator.clone()), &config);

        position.status = if is_expired {
            PositionStatus::Expired
        } else {
            PositionStatus::Liquidated
        };
        set_position(&env, position_id, &position);
        events::emit_position_liquidated(
            &env,
            position_id,
            liquidator,
            result.lender_payout,
            result.liquidator_payout,
            result.borrower_rem,
        );
    }

    /// Return the current collateral health factor for a position, in basis points.
    pub fn health_factor(env: Env, position_id: u64) -> i128 {
        extend_instance_ttl(&env);
        let position = get_position(&env, position_id);
        let config = get_config(&env);
        let oracle_price = oracle::get_price_with_staleness(
            &env,
            &config.oracle_address,
            &position.collateral_currency,
            config.max_price_staleness_secs,
        );
        let collateral_value_usd =
            oracle::collateral_to_usd(position.collateral_amount, oracle_price);
        let owed_usd =
            position.declared_price_usd + accrued_interest_usd(&position, env.ledger().timestamp());

        if owed_usd > 0 {
            collateral_value_usd * 10_000 / owed_usd
        } else {
            10_000
        }
    }

    // ── Read-only views ───────────────────────────────────────────────────────

    /// Return the current platform configuration.
    pub fn get_config(env: Env) -> PlatformConfig {
        extend_instance_ttl(&env);
        crate::storage::get_config(&env)
    }

    /// Return a listing by its ID.
    pub fn get_listing(env: Env, listing_id: u64) -> Listing {
        extend_instance_ttl(&env);
        crate::storage::get_listing(&env, listing_id)
    }

    /// Return a position by its ID.
    pub fn get_position(env: Env, position_id: u64) -> Position {
        extend_instance_ttl(&env);
        crate::storage::get_position(&env, position_id)
    }

    /// Return whether `currency` is currently whitelisted as collateral.
    pub fn is_currency_whitelisted(env: Env, currency: Address) -> bool {
        extend_instance_ttl(&env);
        crate::storage::is_currency_whitelisted(&env, &currency)
    }

    /// Return the Reflector oracle asset symbol mapped to a whitelisted `currency`.
    pub fn get_currency_symbol(env: Env, currency: Address) -> Symbol {
        extend_instance_ttl(&env);
        crate::storage::get_currency_symbol(&env, &currency)
    }

    /// Return the accrued interest in USD (7-decimal fixed-point) for a position
    /// at the current ledger timestamp.
    pub fn get_accrued_interest(env: Env, position_id: u64) -> i128 {
        extend_instance_ttl(&env);
        let position = crate::storage::get_position(&env, position_id);
        accrued_interest_usd(&position, env.ledger().timestamp())
    }
}
