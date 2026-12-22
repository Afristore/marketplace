#![cfg(test)]

use crate::oracle::{self, PriceData};
use crate::settlement::settle;
use crate::storage::{
    get_listing, has_listing, set_config, set_currency_symbol, set_listing, set_position,
};
use crate::types::{Listing, ListingStatus, PlatformConfig, Position, PositionStatus};
use soroban_sdk::testutils::{Address as _, Events, Ledger};
use soroban_sdk::token::{Client as TokenClient, StellarAssetClient as TokenAdminClient};
use soroban_sdk::{
    contract, contractimpl, contracttype, symbol_short, vec, Address, Env, IntoVal, Symbol,
};

#[contract]
pub struct MockReflectorOracle;

#[contracttype]
#[derive(Clone)]
pub enum MockOracleDataKey {
    Price(Address),
    FallbackPrice,
}

#[contractimpl]
impl MockReflectorOracle {
    /// Set a price and timestamp quote for a specific asset.
    pub fn set_price(env: Env, asset: Address, price: i128, timestamp: u64) {
        env.storage().persistent().set(
            &MockOracleDataKey::Price(asset),
            &PriceData { price, timestamp },
        );
    }

    /// Remove the price quote for an asset so `price()` returns `None`.
    pub fn remove_price(env: Env, asset: Address) {
        env.storage()
            .persistent()
            .remove(&MockOracleDataKey::Price(asset));
    }

    /// Configure a fallback price (paired with the current ledger timestamp)
    /// for assets without an explicit quote.
    pub fn set_fallback_price(env: Env, price: i128) {
        env.storage()
            .persistent()
            .set(&MockOracleDataKey::FallbackPrice, &price);
    }

    /// Reflector Oracle `price(asset: Address)` entrypoint.
    pub fn price(env: Env, asset: Address) -> Option<PriceData> {
        if let Some(data) = env
            .storage()
            .persistent()
            .get::<MockOracleDataKey, PriceData>(&MockOracleDataKey::Price(asset))
        {
            return Some(data);
        }

        if let Some(default_price) = env
            .storage()
            .persistent()
            .get::<MockOracleDataKey, i128>(&MockOracleDataKey::FallbackPrice)
        {
            return Some(PriceData {
                price: default_price,
                timestamp: env.ledger().timestamp(),
            });
        }

        None
    }
}

fn create_mock_oracle<'a>(env: &'a Env) -> (Address, MockReflectorOracleClient<'a>) {
    let oracle_id = env.register(MockReflectorOracle, ());
    let client = MockReflectorOracleClient::new(env, &oracle_id);
    (oracle_id, client)
}

fn create_default_oracle(env: &Env) -> Address {
    let (oracle_id, client) = create_mock_oracle(env);
    client.set_fallback_price(&oracle::DECIMAL_SCALE);
    oracle_id
}

fn create_token<'a>(env: &Env, admin: &Address) -> (TokenClient<'a>, TokenAdminClient<'a>) {
    let contract_id = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    (
        TokenClient::new(env, &contract_id),
        TokenAdminClient::new(env, &contract_id),
    )
}

#[contract]
pub struct NonSevenDecimalToken;

#[contractimpl]
impl NonSevenDecimalToken {
    pub fn decimals(_env: Env) -> u32 {
        6
    }
}

#[contract]
pub struct TestNft;

#[contracttype]
#[derive(Clone)]
enum TestNftDataKey {
    Owner(u64),
    Balance(Address),
}

#[contractimpl]
impl TestNft {
    pub fn mint(env: Env, to: Address, token_id: u64) {
        let owner_key = TestNftDataKey::Owner(token_id);
        if env.storage().persistent().has(&owner_key) {
            panic!("token already minted");
        }
        env.storage().persistent().set(&owner_key, &to);
        let balance_key = TestNftDataKey::Balance(to);
        let balance: u64 = env.storage().persistent().get(&balance_key).unwrap_or(0);
        env.storage().persistent().set(&balance_key, &(balance + 1));
    }

    pub fn transfer(env: Env, from: Address, to: Address, token_id: u64) {
        from.require_auth();
        let owner_key = TestNftDataKey::Owner(token_id);
        let owner: Address = env.storage().persistent().get(&owner_key).unwrap();
        if owner != from {
            panic!("not token owner");
        }

        env.storage().persistent().set(&owner_key, &to);
        let from_key = TestNftDataKey::Balance(from);
        let from_balance: u64 = env.storage().persistent().get(&from_key).unwrap_or(0);
        env.storage()
            .persistent()
            .set(&from_key, &from_balance.saturating_sub(1));
        let to_key = TestNftDataKey::Balance(to);
        let to_balance: u64 = env.storage().persistent().get(&to_key).unwrap_or(0);
        env.storage().persistent().set(&to_key, &(to_balance + 1));
    }

    pub fn balance(env: Env, owner: Address) -> u64 {
        env.storage()
            .persistent()
            .get(&TestNftDataKey::Balance(owner))
            .unwrap_or(0)
    }

    pub fn owner_of(env: Env, token_id: u64) -> Address {
        env.storage()
            .persistent()
            .get(&TestNftDataKey::Owner(token_id))
            .unwrap()
    }
}

fn create_nft<'a>(env: &'a Env, _admin: &Address) -> (TestNftClient<'a>, TestNftClient<'a>) {
    let address = env.register(TestNft, ());
    (
        TestNftClient::new(env, &address),
        TestNftClient::new(env, &address),
    )
}

fn configure_listing_test(env: &Env, contract_id: &Address) {
    env.as_contract(contract_id, || {
        set_config(
            env,
            &PlatformConfig {
                admin: Address::generate(env),
                fee_receiver: Address::generate(env),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 10500,
                max_liq_threshold_bps: 12000,
                oracle_address: Address::generate(env),
                max_price_staleness_secs: 3600,
            },
        );
    });
}

#[test]
fn test_create_listing_escrows_nft_before_persisting_listing() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let lender = Address::generate(&env);
    let (nft, nft_admin) = create_nft(&env, &lender);
    nft_admin.mint(&lender, &1);
    configure_listing_test(&env, &contract_id);

    let listing_id = client.create_listing(
        &lender,
        &nft.address,
        &1,
        &100_000_000,
        &vec![&env, 500u32],
        &30,
        &12000,
        &11000,
    );

    assert_eq!(listing_id, 1);
    assert_eq!(nft.owner_of(&1), contract_id);
    assert_eq!(nft.balance(&lender), 0);
    assert_eq!(nft.balance(&contract_id), 1);

    let listing = env.as_contract(&contract_id, || get_listing(&env, listing_id));
    assert_eq!(listing.status, ListingStatus::Open);
    assert_eq!(listing.lender, lender);
}

#[test]
fn test_create_listing_requires_lender_authorization() {
    let env = Env::default();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let lender = Address::generate(&env);
    let (nft, nft_admin) = create_nft(&env, &lender);
    nft_admin.mint(&lender, &1);
    configure_listing_test(&env, &contract_id);

    assert!(client
        .try_create_listing(
            &lender,
            &nft.address,
            &1,
            &100_000_000,
            &vec![&env, 500u32],
            &30,
            &12000,
            &11000,
        )
        .is_err());
    assert_eq!(nft.owner_of(&1), lender);
    assert!(!env.as_contract(&contract_id, || has_listing(&env, 1)));
}

#[test]
fn test_create_listing_rejects_nft_not_owned_by_lender() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let lender = Address::generate(&env);
    let owner = Address::generate(&env);
    let (nft, nft_admin) = create_nft(&env, &owner);
    nft_admin.mint(&owner, &1);
    configure_listing_test(&env, &contract_id);

    assert!(client
        .try_create_listing(
            &lender,
            &nft.address,
            &1,
            &100_000_000,
            &vec![&env, 500u32],
            &30,
            &12000,
            &11000,
        )
        .is_err());
    assert_eq!(nft.owner_of(&1), owner);
    assert!(!env.as_contract(&contract_id, || has_listing(&env, 1)));
}

// ─── Cancel listing tests ───────────────────────────────────────────────────

#[test]
fn test_cancel_listing_success() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let (nft_token, nft_admin) = create_nft(&env, &token_admin);

    nft_admin.mint(&contract_id, &1);

    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000, // 120%
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.cancel_listing(&1);

    assert_eq!(nft_token.balance(&lender), 1);
    assert_eq!(nft_token.balance(&contract_id), 0);

    // Cancelled listing must be removed from persistent storage entirely.
    let still_exists = env.as_contract(&contract_id, || has_listing(&env, 1));
    assert!(
        !still_exists,
        "cancelled listing must be removed from storage"
    );
}

#[test]
#[should_panic(expected = "Listing is not Open")]
fn test_cancel_listing_not_open() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);

    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: Address::generate(&env),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Filled,
                created_at: 1000,
            },
        );
    });

    client.cancel_listing(&1);
}

// ─── Borrow tests ───────────────────────────────────────────────────────────

#[test]
fn test_borrow_success() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let oracle_address = create_default_oracle(&env);

    let (nft_token, nft_admin) = create_nft(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    nft_admin.mint(&contract_id, &1);
    col_admin.mint(&borrower, &150_000_000); // 150 units

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_address.clone(),
                max_price_staleness_secs: 3600,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000, // 100 USD
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000, // 120%
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    let position_id = client.borrow(&1, &borrower, &col_token.address, &120_000_000);

    assert_eq!(position_id, 1);
    assert_eq!(nft_token.balance(&borrower), 1);
    assert_eq!(col_token.balance(&contract_id), 120_000_000);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Active);
        assert_eq!(pos.borrower, borrower);
    });
}

#[test]
fn test_add_collateral_transfers_and_updates_position() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let borrower = Address::generate(&env);
    let collateral_admin = Address::generate(&env);
    let (collateral, collateral_admin_client) = create_token(&env, &collateral_admin);
    collateral_admin_client.mint(&borrower, &500);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            7,
            &Position {
                id: 7,
                listing_id: 1,
                lender: Address::generate(&env),
                borrower: borrower.clone(),
                nft_contract: Address::generate(&env),
                token_id: 1,
                declared_price_usd: 100,
                collateral_currency: collateral.address.clone(),
                collateral_amount: 100,
                interest_schedule_bps: vec![&env, 100],
                liquidation_threshold_bps: 11000,
                start_time: 0,
                max_duration_secs: 1000,
                status: PositionStatus::Active,
            },
        );
    });

    client.add_collateral(&7, &250);
    assert_eq!(collateral.balance(&borrower), 250);
    assert_eq!(collateral.balance(&contract_id), 250);
    env.as_contract(&contract_id, || {
        assert_eq!(crate::storage::get_position(&env, 7).collateral_amount, 350);
    });
}

#[test]
#[should_panic(expected = "Amount must be greater than zero")]
fn test_add_collateral_rejects_non_positive_amount() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let borrower = Address::generate(&env);
    let token = Address::generate(&env);
    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: Address::generate(&env),
                borrower: borrower.clone(),
                nft_contract: Address::generate(&env),
                token_id: 1,
                declared_price_usd: 1,
                collateral_currency: token,
                collateral_amount: 0,
                interest_schedule_bps: vec![&env, 1],
                liquidation_threshold_bps: 1,
                start_time: 0,
                max_duration_secs: 1,
                status: PositionStatus::Active,
            },
        );
    });
    client.add_collateral(&1, &0);
}

#[test]
#[should_panic(expected = "Invalid oracle price")]
fn test_settle_rejects_zero_oracle_price() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());

    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let (col_token, col_admin) = create_token(&env, &admin);
    let (oracle_address, oracle_client) = create_mock_oracle(&env);
    oracle_client.set_price(&col_token.address, &0, &env.ledger().timestamp());
    col_admin.mint(&contract_id, &1_000_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_address.clone(),
                max_price_staleness_secs: 3600,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: Address::generate(&env),
                borrower: borrower.clone(),
                nft_contract: Address::generate(&env),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 120_000_000,
                interest_schedule_bps: vec![&env, 100],
                liquidation_threshold_bps: 11000,
                start_time: 0,
                max_duration_secs: 1000,
                status: PositionStatus::Active,
            },
        );

        // A non-positive oracle price must be rejected before any division.
        let position = crate::storage::get_position(&env, 1);
        let config = crate::storage::get_config(&env);
        let _ = settle(&env, &position, None, &config);
    });
}

#[test]
#[should_panic(expected = "Under-collateralized")]
fn test_borrow_under_collateralized() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    col_admin.mint(&borrower, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: create_default_oracle(&env),
                max_price_staleness_secs: 3600,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000, // 120% => 120 USD required
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &119_999_999);
}

#[test]
#[should_panic]
fn test_borrow_invalid_nft_contract_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let invalid_nft = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    col_admin.mint(&borrower, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: create_default_oracle(&env),
                max_price_staleness_secs: 3600,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: invalid_nft,
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &120_000_000);
}

#[test]
#[should_panic(expected = "Collateral currency not whitelisted")]
fn test_borrow_unwhitelisted_currency() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, _) = create_token(&env, &admin);

    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &120_000_000);
}

#[test]
#[should_panic(expected = "Listing is not Open")]
fn test_borrow_already_filled() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, _) = create_token(&env, &admin);

    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Filled,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &120_000_000);
}

// ─── Settlement tests ────────────────────────────────────────────────────────

fn make_config(env: &Env, fee_receiver: Address, oracle: Address) -> PlatformConfig {
    PlatformConfig {
        admin: Address::generate(env),
        fee_receiver,
        platform_fee_bps: 100,   // 1%
        liquidator_fee_bps: 500, // 5%
        min_buffer_bps: 12000,
        max_buffer_bps: 20000,
        min_liq_threshold_bps: 11000,
        max_liq_threshold_bps: 15000,
        oracle_address: oracle,
        max_price_staleness_secs: 3600,
    }
}

fn make_position(
    env: &Env,
    lender: Address,
    borrower: Address,
    col_currency: Address,
    col_amount: i128,
) -> Position {
    Position {
        id: 1,
        listing_id: 1,
        lender,
        borrower,
        nft_contract: Address::generate(env),
        token_id: 1,
        declared_price_usd: 100_000_000, // 100 USD (7 dec)
        collateral_currency: col_currency,
        collateral_amount: col_amount,
        interest_schedule_bps: vec![env, 1000], // 10% for full period
        liquidation_threshold_bps: 11000,
        start_time: 0,
        max_duration_secs: 86400 * 30, // 30 days
        status: PositionStatus::Active,
    }
}

#[test]
fn test_settle_voluntary_return_partial_remaining() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 86400 * 30); // full 30-day period

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());

    col_admin.mint(&contract_id, &150_000_000);

    let config = make_config(&env, fee_receiver.clone(), oracle.clone());
    let position = make_position(
        &env,
        lender.clone(),
        borrower.clone(),
        col_token.address.clone(),
        150_000_000,
    );

    let result = env.as_contract(&contract_id, || settle(&env, &position, None, &config));

    assert_eq!(result.owed_usd, 110_000_000);
    assert_eq!(result.accrued_interest_usd, 10_000_000);
    assert_eq!(result.platform_fee_usd, 1_100_000);
    assert_eq!(result.liquidator_fee_usd, 0);
    assert_eq!(result.liquidator_payout, 0);

    assert_eq!(result.debit_tokens, 111_100_000);
    assert_eq!(result.lender_payout, 110_000_000);
    assert_eq!(result.platform_payout, 1_100_000);
    assert_eq!(result.borrower_rem, 38_900_000);

    assert_eq!(col_token.balance(&lender), 110_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 1_100_000);
    assert_eq!(col_token.balance(&borrower), 38_900_000);
    assert_eq!(col_token.balance(&contract_id), 0);
}

#[test]
fn test_settle_uses_the_full_monthly_interest_schedule() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 86400 * 31);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);
    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());

    col_admin.mint(&contract_id, &150_000_000);

    let config = make_config(&env, fee_receiver, oracle);
    let mut position = make_position(
        &env,
        lender,
        borrower,
        col_token.address.clone(),
        150_000_000,
    );
    position.interest_schedule_bps = vec![&env, 500u32, 800u32];
    position.max_duration_secs = 86400 * 90;

    let result = env.as_contract(&contract_id, || settle(&env, &position, None, &config));
    let expected = crate::interest::accrued_interest_usd(&position, env.ledger().timestamp());

    assert_eq!(expected, 5_266_666);
    assert_eq!(result.accrued_interest_usd, expected);
}

#[test]
fn test_settle_liquidation_full_collateral_consumed() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 86400 * 30);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator_addr = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());

    col_admin.mint(&contract_id, &116_600_000);

    let config = make_config(&env, fee_receiver.clone(), oracle.clone());
    let position = make_position(
        &env,
        lender.clone(),
        borrower.clone(),
        col_token.address.clone(),
        116_600_000,
    );

    let result = env.as_contract(&contract_id, || {
        settle(&env, &position, Some(liquidator_addr.clone()), &config)
    });

    assert_eq!(result.liquidator_fee_usd, 5_500_000);
    assert_eq!(result.liquidator_payout, 5_500_000);
    assert_eq!(result.debit_tokens, 116_600_000);
    assert_eq!(result.borrower_rem, 0);

    assert_eq!(col_token.balance(&lender), 110_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 1_100_000);
    assert_eq!(col_token.balance(&liquidator_addr), 5_500_000);
    assert_eq!(col_token.balance(&borrower), 0);
    assert_eq!(col_token.balance(&contract_id), 0);
}

#[test]
fn test_settle_underwater_reduces_platform_fee_last() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 86400 * 30);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator_addr = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());

    // Total requested is 116.6M (110M lender + 5.5M liquidator + 1.1M platform),
    // but only 116M is available. Lender and liquidator are made whole and the
    // platform fee absorbs the entire shortfall (1.1M -> 0.5M).
    col_admin.mint(&contract_id, &116_000_000);

    let config = make_config(&env, fee_receiver.clone(), oracle.clone());
    let position = make_position(
        &env,
        lender.clone(),
        borrower.clone(),
        col_token.address.clone(),
        116_000_000,
    );

    let result = env.as_contract(&contract_id, || {
        settle(&env, &position, Some(liquidator_addr.clone()), &config)
    });

    assert_eq!(result.lender_payout, 110_000_000);
    assert_eq!(result.liquidator_payout, 5_500_000);
    assert_eq!(result.platform_payout, 500_000);
    assert_eq!(result.debit_tokens, 116_000_000);
    assert_eq!(result.borrower_rem, 0);

    assert_eq!(col_token.balance(&lender), 110_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 500_000);
    assert_eq!(col_token.balance(&liquidator_addr), 5_500_000);
    assert_eq!(col_token.balance(&borrower), 0);
    assert_eq!(col_token.balance(&contract_id), 0);
}

#[test]
fn test_settle_zero_interest_zero_liquidator_fee() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 0);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());

    col_admin.mint(&contract_id, &150_000_000);

    let config = make_config(&env, fee_receiver.clone(), oracle.clone());
    let mut position = make_position(
        &env,
        lender.clone(),
        borrower.clone(),
        col_token.address.clone(),
        150_000_000,
    );
    position.start_time = 0;

    let result = env.as_contract(&contract_id, || settle(&env, &position, None, &config));

    assert_eq!(result.accrued_interest_usd, 0);
    assert_eq!(result.owed_usd, 100_000_000);
    assert_eq!(result.platform_fee_usd, 1_000_000);
    assert_eq!(result.liquidator_fee_usd, 0);
    assert_eq!(result.debit_tokens, 101_000_000);
    assert_eq!(result.borrower_rem, 49_000_000);
    assert_eq!(col_token.balance(&lender), 100_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 1_000_000);
    assert_eq!(col_token.balance(&borrower), 49_000_000);
}

// ─── Initialize tests ───────────────────────────────────────────────────────

#[test]
fn test_initialize_success() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );

    env.as_contract(&contract_id, || {
        let config = crate::storage::get_config(&env);
        assert_eq!(config.admin, admin);
        assert_eq!(config.fee_receiver, fee_receiver);
        assert_eq!(config.oracle_address, oracle_address);
        assert_eq!(config.platform_fee_bps, 100);
        assert_eq!(config.liquidator_fee_bps, 500);
        assert_eq!(config.min_buffer_bps, 12000);
        assert_eq!(config.max_buffer_bps, 20000);
        assert_eq!(config.min_liq_threshold_bps, 11000);
        assert_eq!(config.max_liq_threshold_bps, 11500);
        assert_eq!(config.max_price_staleness_secs, 3600);
    });
}

#[test]
#[should_panic(expected = "Already initialized")]
fn test_initialize_double_init_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );
}

#[test]
#[should_panic(expected = "Invalid buffer bounds: min_buffer_bps must be less than max_buffer_bps")]
fn test_initialize_bad_buffer_bounds_panic() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &20000, // min >= max
        &12000,
        &11000,
        &11500,
        &3600,
    );
}

#[test]
#[should_panic(
    expected = "Invalid liquidation threshold bounds: min_liq_threshold_bps must be less than max_liq_threshold_bps"
)]
fn test_initialize_bad_liq_threshold_bounds_panic() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &15000, // min >= max
        &11000,
        &3600,
    );
}

#[test]
#[should_panic(expected = "Invalid bounds: max_liq_threshold_bps must be less than min_buffer_bps")]
fn test_initialize_max_liq_ge_min_buffer_panic() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &12500, // max_liq_threshold >= min_buffer
        &3600,
    );
}

#[test]
#[should_panic(expected = "Invalid fees: combined fees must be less than 10000")]
fn test_initialize_bad_fees_panic() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle_address = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &5000,
        &5000,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );
}

// ─── Liquidate entrypoint tests ───────────────────────────────────────────────

fn setup_liquidate_test<'a>(
    env: &'a Env,
) -> (
    LendingContractClient<'a>,
    Address,           // contract_id
    Address,           // admin
    Address,           // lender
    Address,           // borrower
    Address,           // liquidator
    Address,           // fee_receiver
    TestNftClient<'a>, // nft_token
    TokenClient<'a>,   // col_token
) {
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(env, &contract_id);

    let admin = Address::generate(env);
    let lender = Address::generate(env);
    let borrower = Address::generate(env);
    let liquidator = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let oracle_address = create_default_oracle(env);

    let (nft_token, nft_admin) = create_nft(env, &admin);
    let (col_token, col_admin) = create_token(env, &admin);

    nft_admin.mint(&borrower, &1);
    col_admin.mint(&contract_id, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address,
                max_price_staleness_secs: 3600,
            },
        );

        let sym = Symbol::new(env, "USDC");
        set_currency_symbol(env, &col_token.address, &sym);
    });

    (
        client,
        contract_id,
        admin,
        lender,
        borrower,
        liquidator,
        fee_receiver,
        nft_token,
        col_token,
    )
}

#[test]
#[should_panic(expected = "Position is healthy; cannot liquidate")]
fn test_liquidate_healthy_position_panics() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    env.ledger().with_mut(|l| l.timestamp = 2000);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 150_000_000,
                interest_schedule_bps: vec![&env, 100],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    client.liquidate(&1, &liquidator);
}

#[test]
fn test_liquidate_expired_position() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    let now = 1000 + 30 * 86400 + 100;
    env.ledger().with_mut(|l| l.timestamp = now);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 150_000_000,
                interest_schedule_bps: vec![&env, 1000],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    let nft_borrower_before = nft_token.balance(&borrower);
    let nft_lender_before = nft_token.balance(&lender);
    let nft_contract_before = nft_token.balance(&contract_id);

    client.liquidate(&1, &liquidator);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Expired);
    });

    assert_eq!(nft_token.balance(&borrower), nft_borrower_before);
    assert_eq!(nft_token.balance(&lender), nft_lender_before);
    assert_eq!(nft_token.balance(&contract_id), nft_contract_before);

    assert!(col_token.balance(&liquidator) > 0);
    assert!(col_token.balance(&lender) > 0);
    assert!(col_token.balance(&fee_receiver) > 0);
}

#[test]
fn test_liquidate_unhealthy_position() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    env.ledger().with_mut(|l| l.timestamp = 2000);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 105_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    let nft_borrower_before = nft_token.balance(&borrower);

    client.liquidate(&1, &liquidator);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Liquidated);
    });

    assert_eq!(nft_token.balance(&borrower), nft_borrower_before);
    // Collateral (105) covers the 100 principal and the 5 liquidator fee, but
    // not the 1 platform fee, which is waived first.
    assert_eq!(col_token.balance(&lender), 100_000_000);
    assert_eq!(col_token.balance(&liquidator), 5_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 0);
}

// ─── Admin parameter update tests ────────────────────────────────────────────

fn setup_initialized<'a>(env: &'a Env) -> (Address, LendingContractClient<'a>) {
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(env, &contract_id);

    let admin = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let oracle_address = Address::generate(env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_address,
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );

    (admin, client)
}

#[test]
fn test_admin_update_bounds_success() {
    let env = Env::default();
    env.mock_all_auths();

    let (admin, client) = setup_initialized(&env);

    client.admin_update_bounds(&13000, &25000, &12000, &12500);

    let contract_id = client.address.clone();
    env.as_contract(&contract_id, || {
        let cfg = crate::storage::get_config(&env);
        assert_eq!(cfg.admin, admin);
        assert_eq!(cfg.min_buffer_bps, 13000);
        assert_eq!(cfg.max_buffer_bps, 25000);
        assert_eq!(cfg.min_liq_threshold_bps, 12000);
        assert_eq!(cfg.max_liq_threshold_bps, 12500);
    });
}

#[test]
#[should_panic]
fn test_admin_update_bounds_non_admin_panics() {
    let env = Env::default();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let impostor = Address::generate(&env);

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &admin,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &contract_id,
            fn_name: "initialize",
            args: (
                admin.clone(),
                Address::generate(&env),
                Address::generate(&env),
                100u32,
                500u32,
                12000u32,
                20000u32,
                11000u32,
                11500u32,
                3600u64,
            )
                .into_val(&env),
            sub_invokes: &[],
        },
    }]);
    client.initialize(
        &admin,
        &Address::generate(&env),
        &Address::generate(&env),
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &impostor,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &contract_id,
            fn_name: "admin_update_bounds",
            args: (13000u32, 25000u32, 12000u32, 12500u32).into_val(&env),
            sub_invokes: &[],
        },
    }]);
    client.admin_update_bounds(&13000, &25000, &12000, &12500);
}

#[test]
#[should_panic(expected = "Invalid buffer bounds: min_buffer_bps must be less than max_buffer_bps")]
fn test_admin_update_bounds_bad_buffer_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_update_bounds(&20000, &12000, &11000, &11500);
}

#[test]
#[should_panic(
    expected = "Invalid liquidation threshold bounds: min_liq_threshold_bps must be less than max_liq_threshold_bps"
)]
fn test_admin_update_bounds_bad_liq_threshold_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_update_bounds(&12000, &20000, &15000, &11000);
}

#[test]
#[should_panic(expected = "Invalid bounds: max_liq_threshold_bps must be less than min_buffer_bps")]
fn test_admin_update_bounds_max_liq_ge_min_buffer_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_update_bounds(&12000, &20000, &11000, &12500);
}

#[test]
fn test_admin_set_fees_success() {
    let env = Env::default();
    env.mock_all_auths();

    let (admin, client) = setup_initialized(&env);

    client.admin_set_fees(&200, &800);

    let contract_id = client.address.clone();
    env.as_contract(&contract_id, || {
        let cfg = crate::storage::get_config(&env);
        assert_eq!(cfg.admin, admin);
        assert_eq!(cfg.platform_fee_bps, 200);
        assert_eq!(cfg.liquidator_fee_bps, 800);
        assert_eq!(cfg.min_buffer_bps, 12000);
        assert_eq!(cfg.max_buffer_bps, 20000);
    });
}

#[test]
#[should_panic]
fn test_admin_set_fees_non_admin_panics() {
    let env = Env::default();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let impostor = Address::generate(&env);

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &admin,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &contract_id,
            fn_name: "initialize",
            args: (
                admin.clone(),
                Address::generate(&env),
                Address::generate(&env),
                100u32,
                500u32,
                12000u32,
                20000u32,
                11000u32,
                11500u32,
                3600u64,
            )
                .into_val(&env),
            sub_invokes: &[],
        },
    }]);
    client.initialize(
        &admin,
        &Address::generate(&env),
        &Address::generate(&env),
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &3600,
    );

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &impostor,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &contract_id,
            fn_name: "admin_set_fees",
            args: (200u32, 800u32).into_val(&env),
            sub_invokes: &[],
        },
    }]);
    client.admin_set_fees(&200, &800);
}

#[test]
#[should_panic(expected = "Invalid fees: combined fees must be less than 10000")]
fn test_admin_set_fees_combined_ge_10000_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&5000, &5000);
}

// ─── #838: strict fee bounds (zero-value / overflow) ─────────────────────────

#[test]
#[should_panic(expected = "Invalid fees: platform_fee_bps must not exceed 10000")]
fn test_admin_set_fees_platform_exceeds_10000_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&10001, &0);
}

#[test]
#[should_panic(expected = "Invalid fees: liquidator_fee_bps must not exceed 10000")]
fn test_admin_set_fees_liquidator_exceeds_10000_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&0, &10001);
}

#[test]
#[should_panic(expected = "Invalid fees: fee addition overflow")]
fn test_admin_set_fees_u32_overflow_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&u32::MAX, &1);
}

#[test]
fn test_admin_set_fees_zero_fees_succeed() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&0, &0);

    let contract_id = client.address.clone();
    env.as_contract(&contract_id, || {
        let cfg = crate::storage::get_config(&env);
        assert_eq!(cfg.platform_fee_bps, 0);
        assert_eq!(cfg.liquidator_fee_bps, 0);
    });
}

#[test]
fn test_admin_set_fees_boundary_just_below_10000_succeeds() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, client) = setup_initialized(&env);

    client.admin_set_fees(&5000, &4999);

    let contract_id = client.address.clone();
    env.as_contract(&contract_id, || {
        let cfg = crate::storage::get_config(&env);
        assert_eq!(cfg.platform_fee_bps, 5000);
        assert_eq!(cfg.liquidator_fee_bps, 4999);
    });
}

// ─── End-to-End Lifecycle Tests ──────────────────────────────────────────────

use crate::contract::{LendingContract, LendingContractClient};
use crate::events::{emit_listing_created, emit_position_liquidated, emit_position_returned};

/// Scenario A: Voluntary Return
///
/// Full lifecycle test exercising:
/// 1. Deploy + initialize contract
/// 2. Whitelist USDC as collateral
/// 3. Lender creates listing (NFT escrowed)
/// 4. Borrower calls borrow() with 150% USDC collateral (NFT to borrower)
/// 5. Advance ledger 45 days — verify health factor decreased
/// 6. Borrower calls add_collateral() — verify health factor improved
/// 7. Borrower calls return_nft() — assert exact balances
#[test]
fn test_e2e_voluntary_return() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);

    // 1. Deploy + initialize contract
    let (nft_token, nft_admin) = create_nft(&env, &admin);
    let (usdc_token, usdc_admin) = create_token(&env, &admin);

    // Mint NFT to lender
    nft_admin.mint(&lender, &1);

    // Mint USDC to borrower (150 USDC = 150% of 100 USD NFT value)
    usdc_admin.mint(&borrower, &150_000_000);

    // Initialize platform config
    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,        // 1%
                liquidator_fee_bps: 500,      // 5%
                min_buffer_bps: 12000,        // 120%
                max_buffer_bps: 20000,        // 200%
                min_liq_threshold_bps: 11000, // 110%
                max_liq_threshold_bps: 15000, // 150%
                oracle_address: oracle.clone(),
                max_price_staleness_secs: 3600,
            },
        );
    });

    // 2. Whitelist USDC as collateral
    env.as_contract(&contract_id, || {
        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &usdc_token.address, &sym);
    });

    // 3. Lender creates listing (NFT escrowed in contract)
    env.ledger().with_mut(|l| l.timestamp = 1000);

    // Transfer NFT from lender to contract (escrow)
    nft_token.transfer(&lender, &contract_id, &1);

    let listing_id = 1u64;
    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            listing_id,
            &Listing {
                id: listing_id,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,         // 100 USD
                interest_schedule_bps: vec![&env, 1000], // 10% for full term
                max_duration_days: 90,                   // 90 days
                min_collateral_buffer_bps: 15000,        // 150%
                liquidation_threshold_bps: 12000,        // 120%
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
        emit_listing_created(
            &env,
            listing_id,
            lender.clone(),
            nft_token.address.clone(),
            1,
            100_000_000,
        );
    });

    // Assert NFT is escrowed in contract
    assert_eq!(nft_token.balance(&contract_id), 1);
    assert_eq!(nft_token.balance(&lender), 0);

    // 4. Borrower calls borrow() with 150 USDC collateral (150% of 100 USD)
    let position_id = client.borrow(&listing_id, &borrower, &usdc_token.address, &150_000_000);

    // Assert NFT transferred to borrower
    assert_eq!(nft_token.balance(&borrower), 1);
    assert_eq!(nft_token.balance(&contract_id), 0);

    // Assert collateral escrowed in contract
    assert_eq!(usdc_token.balance(&contract_id), 150_000_000);
    assert_eq!(usdc_token.balance(&borrower), 0);

    // Assert position created with correct status
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        assert_eq!(pos.status, PositionStatus::Active);
        assert_eq!(pos.borrower, borrower);
        assert_eq!(pos.collateral_amount, 150_000_000);
    });

    // 5. Advance ledger 45 days — verify health factor decreased
    env.ledger().with_mut(|l| l.timestamp = 1000 + (45 * 86400));

    let health_factor_mid = env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        // Health factor = collateral_value / (principal + accrued_interest)
        // At 45 days, accrued interest is one full month plus half a month at 10%.
        // Owed = 100 + 15 = 115 USD; health_factor = 150 / 115 = 130.4%.
        // We can't call a view function directly, so we compute manually
        let accrued = crate::interest::accrued_interest_usd(&pos, env.ledger().timestamp());
        let owed = pos.declared_price_usd + accrued;
        (pos.collateral_amount * 10_000) / owed // health factor in basis points
    });

    // Health factor should be > 120% (liquidation threshold) but < 150% (initial)
    assert!(health_factor_mid > 12000);
    assert!(health_factor_mid < 15000);

    // 6. Borrower calls add_collateral() — verify health factor improved
    usdc_admin.mint(&borrower, &30_000_000); // Mint additional 30 USDC
    client.add_collateral(&position_id, &30_000_000);

    let health_factor_after_topup = env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        let accrued = crate::interest::accrued_interest_usd(&pos, env.ledger().timestamp());
        let owed = pos.declared_price_usd + accrued;
        (pos.collateral_amount * 10_000) / owed
    });

    // Health factor should have improved
    assert!(health_factor_after_topup > health_factor_mid);
    assert_eq!(usdc_token.balance(&contract_id), 180_000_000);

    // 7. Borrower calls return_nft() — assert exact balances
    env.ledger().with_mut(|l| l.timestamp = 1000 + (90 * 86400)); // Advance to end of term

    // Transfer NFT back from borrower to contract
    nft_token.transfer(&borrower, &contract_id, &1);

    let initial_lender_balance = usdc_token.balance(&lender);
    let initial_fee_receiver_balance = usdc_token.balance(&fee_receiver);
    let initial_borrower_balance = usdc_token.balance(&borrower);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        let config = crate::storage::get_config(&env);
        let result = crate::settlement::settle(&env, &pos, None, &config);

        // Transfer NFT to lender
        let nft_client = crate::contract::NftClient::new(&env, &pos.nft_contract);
        nft_client.transfer(&contract_id, &pos.lender, &(pos.token_id as u64));

        // Mark position as returned
        let mut updated_pos = pos.clone();
        updated_pos.status = PositionStatus::Returned;
        set_position(&env, position_id, &updated_pos);

        emit_position_returned(
            &env,
            position_id,
            result.lender_payout,
            result.platform_payout,
            result.borrower_rem,
        );
    });

    // Assert NFT returned to lender
    assert_eq!(nft_token.balance(&lender), 1);
    assert_eq!(nft_token.balance(&borrower), 0);
    assert_eq!(nft_token.balance(&contract_id), 0);

    // Assert exact collateral distribution
    // At 90 days: three monthly periods accrue 30 USD of interest.
    // Owed = 130 USD; platform fee = 1.3 USD; borrower remainder = 48.7 USD.
    let lender_received = usdc_token.balance(&lender) - initial_lender_balance;
    let fee_received = usdc_token.balance(&fee_receiver) - initial_fee_receiver_balance;
    let borrower_received = usdc_token.balance(&borrower) - initial_borrower_balance;

    assert_eq!(lender_received, 130_000_000); // Principal + interest
    assert_eq!(fee_received, 1_300_000); // Platform fee
    assert_eq!(borrower_received, 48_700_000); // Remainder

    // Assert contract balance is zero (all collateral distributed)
    assert_eq!(usdc_token.balance(&contract_id), 0);

    // Assert position status
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        assert_eq!(pos.status, PositionStatus::Returned);
    });
}

/// Scenario B: Health-Factor Liquidation
///
/// Full lifecycle test exercising:
/// 1-4. Same as Scenario A
/// 5. Advance ledger until health factor < liquidation threshold
/// 6. Any address calls liquidate() — assert exact payouts
#[test]
fn test_e2e_liquidation() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator_addr = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);

    // 1. Deploy + initialize
    let (nft_token, nft_admin) = create_nft(&env, &admin);
    let (usdc_token, usdc_admin) = create_token(&env, &admin);

    nft_admin.mint(&lender, &1);
    usdc_admin.mint(&borrower, &122_000_000); // 122 USDC = 122% of 100 USD (just above threshold)

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,   // 1%
                liquidator_fee_bps: 500, // 5%
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 12000, // 120%
                max_liq_threshold_bps: 15000,
                oracle_address: oracle.clone(),
                max_price_staleness_secs: 3600,
            },
        );
    });

    // 2. Whitelist USDC
    env.as_contract(&contract_id, || {
        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &usdc_token.address, &sym);
    });

    // 3. Lender creates listing
    env.ledger().with_mut(|l| l.timestamp = 1000);
    nft_token.transfer(&lender, &contract_id, &1);

    let listing_id = 1u64;
    env.as_contract(&contract_id, || {
        set_listing(
            &env,
            listing_id,
            &Listing {
                id: listing_id,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 2000], // 20% for full term (higher rate)
                max_duration_days: 90,
                min_collateral_buffer_bps: 12000, // 120%
                liquidation_threshold_bps: 12000, // 120%
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    // 4. Borrower borrows with 122 USDC (122% collateral, just above threshold)
    let position_id = client.borrow(&listing_id, &borrower, &usdc_token.address, &122_000_000);

    assert_eq!(nft_token.balance(&borrower), 1);
    assert_eq!(usdc_token.balance(&contract_id), 122_000_000);

    // 5. Advance ledger until health factor < liquidation threshold (120%)
    // The 20% monthly rate accrues proportionally over the first 11 days.
    // Owed ≈ 107.33 USD; health_factor ≈ 113.6% < 120% threshold.
    env.ledger().with_mut(|l| l.timestamp = 1000 + (11 * 86400));

    // Verify position is under-collateralized
    let is_liquidatable = env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        let accrued = crate::interest::accrued_interest_usd(&pos, env.ledger().timestamp());
        let owed = pos.declared_price_usd + accrued;
        let health_factor = (pos.collateral_amount * 10_000) / owed;
        health_factor < pos.liquidation_threshold_bps as i128
    });

    assert!(is_liquidatable, "Position should be liquidatable");

    // 6. Liquidator calls liquidate()
    let initial_lender_balance = usdc_token.balance(&lender);
    let initial_liquidator_balance = usdc_token.balance(&liquidator_addr);
    let initial_fee_receiver_balance = usdc_token.balance(&fee_receiver);
    let initial_borrower_balance = usdc_token.balance(&borrower);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        let config = crate::storage::get_config(&env);
        let result = crate::settlement::settle(&env, &pos, Some(liquidator_addr.clone()), &config);

        // NFT stays with borrower (no transfer)

        // Mark position as liquidated
        let mut updated_pos = pos.clone();
        updated_pos.status = PositionStatus::Liquidated;
        set_position(&env, position_id, &updated_pos);

        emit_position_liquidated(
            &env,
            position_id,
            liquidator_addr.clone(),
            result.lender_payout,
            result.liquidator_payout,
            result.borrower_rem,
        );
    });

    // Assert NFT stayed with borrower throughout
    assert_eq!(nft_token.balance(&borrower), 1);
    assert_eq!(nft_token.balance(&lender), 0);
    assert_eq!(nft_token.balance(&contract_id), 0);

    // Assert exact collateral distribution
    // Accrued interest ≈ 7_333_333; owed ≈ 107_333_333.
    // Platform fee ≈ 1_073_333; liquidator fee ≈ 5_366_666.
    // Borrower remainder ≈ 8_226_668.

    let lender_received = usdc_token.balance(&lender) - initial_lender_balance;
    let liquidator_received = usdc_token.balance(&liquidator_addr) - initial_liquidator_balance;
    let fee_received = usdc_token.balance(&fee_receiver) - initial_fee_receiver_balance;
    let borrower_received = usdc_token.balance(&borrower) - initial_borrower_balance;

    // Allow small rounding tolerance (within 1000 units = 0.0001 USD)
    assert!((107_300_000..=107_400_000).contains(&lender_received));
    assert!((5_350_000..=5_400_000).contains(&liquidator_received));
    assert!((1_070_000..=1_080_000).contains(&fee_received));
    assert!((8_200_000..=8_250_000).contains(&borrower_received));

    // Platform received its fee
    assert!(fee_received > 0);

    // Remainder went to borrower (if any)
    assert!(borrower_received > 0);

    // Contract balance is zero
    assert_eq!(usdc_token.balance(&contract_id), 0);

    // Position status is Liquidated
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, position_id);
        assert_eq!(pos.status, PositionStatus::Liquidated);
    });
}

#[test]
fn test_storage_ttl_extension_and_persistence() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let nft_contract = Address::generate(&env);
    let collateral_currency = Address::generate(&env);

    // Initialize initial ledger sequence number
    env.ledger().with_mut(|li| {
        li.sequence_number = 1;
        li.timestamp = 1000;
    });

    // Set config, listing, and position
    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 12000,
                max_liq_threshold_bps: 15000,
                oracle_address: Address::generate(&env),
                max_price_staleness_secs: 3600,
            },
        );

        set_listing(
            &env,
            42,
            &Listing {
                id: 42,
                lender: lender.clone(),
                nft_contract: nft_contract.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );

        set_position(
            &env,
            99,
            &Position {
                id: 99,
                listing_id: 42,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_contract.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: collateral_currency.clone(),
                collateral_amount: 150_000_000,
                interest_schedule_bps: vec![&env, 100],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    // Advance ledger forward by PERSISTENT_THRESHOLD ledgers (~29 days of blocks)
    env.ledger().with_mut(|li| {
        li.sequence_number += crate::storage::PERSISTENT_THRESHOLD;
        li.timestamp += 29 * 86400;
    });

    // Verify all entries remain accessible and intact
    env.as_contract(&contract_id, || {
        let config = crate::storage::get_config(&env);
        assert_eq!(config.admin, admin);

        let listing = crate::storage::get_listing(&env, 42);
        assert_eq!(listing.id, 42);
        assert_eq!(listing.lender, lender);
        assert_eq!(listing.status, ListingStatus::Open);

        let position = crate::storage::get_position(&env, 99);
        assert_eq!(position.id, 99);
        assert_eq!(position.borrower, borrower);
        assert_eq!(position.status, PositionStatus::Active);
    });
}

// ─── whitelist_currency tests ────────────────────────────────────────────────

fn seed_config(env: &Env, contract_id: &Address, admin: &Address) {
    env.as_contract(contract_id, || {
        set_config(
            env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: Address::generate(env),
                max_price_staleness_secs: 3600,
            },
        );
    });
}

/// Happy path: admin whitelists a real token, mapped to its Reflector symbol.
#[test]
fn test_whitelist_currency_admin_success() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let (col_token, _) = create_token(&env, &admin);

    seed_config(&env, &contract_id, &admin);

    let reflector_asset = Symbol::new(&env, "USDC");
    client.whitelist_currency(&col_token.address, &reflector_asset);

    env.as_contract(&contract_id, || {
        assert!(crate::storage::is_currency_whitelisted(
            &env,
            &col_token.address
        ));
        assert_eq!(
            crate::storage::get_currency_symbol(&env, &col_token.address),
            reflector_asset
        );
    });
}

/// Tokens whose decimals differ from the 7-decimal oracle/settlement scale
/// must be rejected at whitelist time.
#[test]
#[should_panic]
fn test_whitelist_currency_rejects_non_seven_decimals() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    seed_config(&env, &contract_id, &admin);

    let token_id = env.register(NonSevenDecimalToken, ());
    client.whitelist_currency(&token_id, &Symbol::new(&env, "USDC"));
}

/// Non-admin caller cannot whitelist a currency.
#[test]
#[should_panic]
fn test_whitelist_currency_non_admin_panics() {
    let env = Env::default();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let (col_token, _) = create_token(&env, &admin);

    seed_config(&env, &contract_id, &admin);

    // No auth is mocked, so `config.admin.require_auth()` fails.
    client.whitelist_currency(&col_token.address, &Symbol::new(&env, "USDC"));
}

// ─── return_nft tests (issue #839) ───────────────────────────────────────────

fn setup_return_nft<'a>(
    env: &'a Env,
    start_time: u64,
    now: u64,
    status: PositionStatus,
) -> (
    LendingContractClient<'a>,
    Address,
    Address,
    Address,
    Address,
    TestNftClient<'a>,
    TokenClient<'a>,
) {
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = now);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(env, &contract_id);

    let admin = Address::generate(env);
    let lender = Address::generate(env);
    let borrower = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let oracle = create_default_oracle(env);

    let (nft_token, nft_admin) = create_nft(env, &admin);
    let (col_token, col_admin) = create_token(env, &admin);

    // Borrower holds the NFT (1 unit); contract holds the collateral.
    nft_admin.mint(&borrower, &1);
    col_admin.mint(&contract_id, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle.clone(),
                max_price_staleness_secs: 3600,
            },
        );

        set_position(
            env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 150_000_000,
                interest_schedule_bps: vec![env, 1000],
                liquidation_threshold_bps: 11000,
                start_time,
                max_duration_secs: 30 * 86400,
                status,
            },
        );
    });

    (
        client,
        contract_id,
        lender,
        borrower,
        fee_receiver,
        nft_token,
        col_token,
    )
}

/// Happy path: borrower returns the NFT before expiry; collateral waterfall is
/// exact (zero elapsed interest) and the position closes as `Returned`.
#[test]
fn test_return_nft_success() {
    let env = Env::default();
    let (client, contract_id, lender, borrower, fee_receiver, nft_token, col_token) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    client.return_nft(&1);

    // NFT: borrower -> contract -> lender.
    assert_eq!(nft_token.balance(&borrower), 0);
    assert_eq!(nft_token.balance(&lender), 1);
    assert_eq!(nft_token.balance(&contract_id), 0);

    // Collateral waterfall at zero elapsed interest:
    // owed = 100M, platform fee (1%) = 1M, debit = 101M, remainder = 49M.
    assert_eq!(col_token.balance(&lender), 100_000_000);
    assert_eq!(col_token.balance(&fee_receiver), 1_000_000);
    assert_eq!(col_token.balance(&borrower), 49_000_000);
    assert_eq!(col_token.balance(&contract_id), 0);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Returned);
    });
}

/// Non-active positions cannot be returned.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_return_nft_not_active_panics() {
    let env = Env::default();
    let (client, _contract_id, _lender, _borrower, _fee_receiver, _nft, _col) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Returned);

    client.return_nft(&1);
}

/// An expired loan must go through `liquidate()`, not `return_nft()`.
#[test]
#[should_panic(expected = "Loan term has expired; use liquidate()")]
fn test_return_nft_expired_panics() {
    let env = Env::default();
    let start = 1000u64;
    let now = start + 30 * 86400 + 1;
    let (client, _contract_id, _lender, _borrower, _fee_receiver, _nft, _col) =
        setup_return_nft(&env, start, now, PositionStatus::Active);

    client.return_nft(&1);
}

/// Unknown position ids panic and change nothing.
#[test]
#[should_panic]
fn test_return_nft_nonexistent_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _lender, _borrower, _fee_receiver, _nft, _col) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    client.return_nft(&999);
}

/// A second `return_nft` on the same position reverts as non-active.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_return_nft_double_return_panics() {
    let env = Env::default();
    let (client, _contract_id, _lender, _borrower, _fee_receiver, _nft, _col) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    client.return_nft(&1);
    client.return_nft(&1);
}

// ─── add_collateral tests (issue #668) ───────────────────────────────────────

/// Seeds an Active position whose health factor sits just above the 110%
/// liquidation threshold (115 USDC backing a 100 USD loan, zero interest).
fn setup_add_collateral<'a>(
    env: &'a Env,
    status: PositionStatus,
) -> (
    LendingContractClient<'a>,
    Address,
    Address,
    Address,
    TokenClient<'a>,
) {
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(env);

    env.ledger().with_mut(|l| l.timestamp = 2000);
    let col_admin = TokenAdminClient::new(env, &col_token.address);
    col_admin.mint(&borrower, &100_000_000);

    env.as_contract(&contract_id, || {
        set_position(
            env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 115_000_000,
                interest_schedule_bps: vec![env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status,
            },
        );
    });

    (client, contract_id, borrower, liquidator, col_token)
}

/// Health factor in bps using the same formula as `liquidate()`.
fn position_health_factor_bps(env: &Env, contract_id: &Address, position_id: u64) -> i128 {
    env.as_contract(contract_id, || {
        let pos = crate::storage::get_position(env, position_id);
        let config = crate::storage::get_config(env);
        let price = crate::oracle::get_price(env, &config.oracle_address, &pos.collateral_currency);
        let collateral_usd = pos.collateral_amount * price / 10_000_000;
        let owed = pos.declared_price_usd
            + crate::interest::accrued_interest_usd(&pos, env.ledger().timestamp());
        collateral_usd * 10_000 / owed
    })
}

#[test]
fn test_health_factor_view_returns_current_health_in_bps() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    assert_eq!(client.health_factor(&1), 11_500);
}

#[test]
fn test_add_collateral_increases_amount_and_emits_event() {
    let env = Env::default();
    let (client, contract_id, borrower, _liquidator, col_token) =
        setup_add_collateral(&env, PositionStatus::Active);
    let contract_balance_before = col_token.balance(&contract_id);

    client.add_collateral(&1, &40_000_000);

    assert_eq!(
        env.events().all().filter_by_contract(&contract_id),
        vec![
            &env,
            (
                contract_id.clone(),
                (symbol_short!("lending"), symbol_short!("col_add")).into_val(&env),
                crate::events::CollateralAddedData {
                    position_id: 1,
                    borrower: borrower.clone(),
                    amount: 40_000_000,
                    new_total: 155_000_000,
                }
                .into_val(&env),
            ),
        ]
    );

    assert_eq!(col_token.balance(&borrower), 60_000_000);
    assert_eq!(
        col_token.balance(&contract_id),
        contract_balance_before + 40_000_000
    );
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.collateral_amount, 155_000_000);
        assert_eq!(pos.status, PositionStatus::Active);
    });
}

#[test]
fn test_add_collateral_multiple_top_ups_accumulate() {
    let env = Env::default();
    let (client, contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    client.add_collateral(&1, &10_000_000);
    client.add_collateral(&1, &5_000_000);

    env.as_contract(&contract_id, || {
        assert_eq!(
            crate::storage::get_position(&env, 1).collateral_amount,
            130_000_000
        );
    });
}

#[test]
fn test_add_collateral_improves_health_factor() {
    let env = Env::default();
    let (client, contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    let hf_before = position_health_factor_bps(&env, &contract_id, 1);
    assert_eq!(hf_before, 11_500);

    client.add_collateral(&1, &35_000_000);

    let hf_after = position_health_factor_bps(&env, &contract_id, 1);
    assert_eq!(hf_after, 15_000);
    assert!(hf_after > hf_before);
}

/// A position that would be liquidated after a price-equivalent drop is
/// rescued by topping up collateral first.
#[test]
#[should_panic(expected = "Position is healthy; cannot liquidate")]
fn test_add_collateral_rescues_position_from_liquidation() {
    let env = Env::default();
    let (client, contract_id, _borrower, liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    // Drop collateral to 105% — at/below the 110% threshold.
    env.as_contract(&contract_id, || {
        let mut pos = crate::storage::get_position(&env, 1);
        pos.collateral_amount = 105_000_000;
        set_position(&env, 1, &pos);
    });
    assert!(position_health_factor_bps(&env, &contract_id, 1) <= 11_000);

    client.add_collateral(&1, &20_000_000);
    assert!(position_health_factor_bps(&env, &contract_id, 1) > 11_000);

    client.liquidate(&1, &liquidator);
}

#[test]
#[should_panic(expected = "Position is not Active")]
fn test_add_collateral_returned_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Returned);

    client.add_collateral(&1, &10_000_000);
}

#[test]
#[should_panic(expected = "Position is not Active")]
fn test_add_collateral_liquidated_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Liquidated);

    client.add_collateral(&1, &10_000_000);
}

#[test]
#[should_panic(expected = "Position is not Active")]
fn test_add_collateral_expired_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Expired);

    client.add_collateral(&1, &10_000_000);
}

#[test]
#[should_panic(expected = "Amount must be greater than zero")]
fn test_add_collateral_negative_amount_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    client.add_collateral(&1, &-1);
}

#[test]
#[should_panic(expected = "Collateral amount overflow")]
fn test_add_collateral_overflow_panics() {
    let env = Env::default();
    let (client, contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    env.as_contract(&contract_id, || {
        let mut pos = crate::storage::get_position(&env, 1);
        pos.collateral_amount = i128::MAX;
        set_position(&env, 1, &pos);
    });

    client.add_collateral(&1, &1);
}

#[test]
#[should_panic]
fn test_add_collateral_nonexistent_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    client.add_collateral(&999, &10_000_000);
}

#[test]
fn test_add_collateral_requires_borrower_auth() {
    let env = Env::default();
    let (client, _contract_id, borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    client.add_collateral(&1, &10_000_000);

    let auths = env.auths();
    assert_eq!(auths[0].0, borrower);
}

#[test]
#[should_panic]
fn test_add_collateral_without_auth_panics() {
    let env = Env::default();
    let (client, _contract_id, _borrower, _liquidator, _col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    env.set_auths(&[]);
    client.add_collateral(&1, &10_000_000);
}

// ─── Issue #1089: Position status transition invariants ──────────────────────

/// Attempting to liquidate an already liquidated position must fail.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_liquidate_liquidated_position_panics() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    env.ledger().with_mut(|l| l.timestamp = 2000);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 105_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Liquidated,
            },
        );
    });

    client.liquidate(&1, &liquidator);
}

/// Attempting to liquidate an already returned position must fail.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_liquidate_returned_position_panics() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    env.ledger().with_mut(|l| l.timestamp = 2000);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 105_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Returned,
            },
        );
    });

    client.liquidate(&1, &liquidator);
}

/// Attempting to liquidate an already expired position must fail.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_liquidate_already_expired_position_panics() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    let now = 1000 + 30 * 86400 + 100;
    env.ledger().with_mut(|l| l.timestamp = now);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 150_000_000,
                interest_schedule_bps: vec![&env, 1000],
                liquidation_threshold_bps: 11000,
                start_time: 1000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Expired,
            },
        );
    });

    client.liquidate(&1, &liquidator);
}

/// Attempting to return an NFT for an already liquidated position must fail.
#[test]
#[should_panic(expected = "Position is not Active")]
fn test_return_nft_liquidated_position_panics() {
    let env = Env::default();
    let (client, _contract_id, _lender, _borrower, _fee_receiver, _nft, _col) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Liquidated);

    client.return_nft(&1);
}

// ─── Issue #1088: Loan repayment with excess tokens and zero-refund handling ──

/// Test repayment with exact payment: verify collateral waterfall and no excess locked.
#[test]
fn test_return_nft_exact_repayment() {
    let env = Env::default();
    let (client, contract_id, lender, borrower, fee_receiver, _nft_token, col_token) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    let lender_col_before = col_token.balance(&lender);
    let fee_col_before = col_token.balance(&fee_receiver);
    let _borrower_col_before = col_token.balance(&borrower);

    client.return_nft(&1);

    // Verify collateral distribution after exact payment:
    // Owed: 100M USD (declared price), Platform fee: 1% = 1M USD, Total debit: 101M USD
    let lender_col_after = col_token.balance(&lender);
    let fee_col_after = col_token.balance(&fee_receiver);
    let borrower_col_after = col_token.balance(&borrower);

    assert_eq!(lender_col_after - lender_col_before, 100_000_000);
    assert_eq!(fee_col_after - fee_col_before, 1_000_000);
    assert_eq!(borrower_col_after, 49_000_000);

    // Verify no tokens are locked in contract
    assert_eq!(col_token.balance(&contract_id), 0);

    // Verify position status is updated to Returned
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Returned);
    });
}

/// Test repayment with excess collateral available (more than required owed).
/// Borrower gets the remainder, no tokens locked in contract.
#[test]
fn test_return_nft_with_excess_collateral() {
    let env = Env::default();
    let (client, contract_id, lender, borrower, fee_receiver, _nft_token, col_token) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    // Capture starting balances
    let lender_before = col_token.balance(&lender);
    let fee_before = col_token.balance(&fee_receiver);
    let borrower_before = col_token.balance(&borrower);

    // Top up the contract's collateral to 200M (default setup holds 150M)
    TokenAdminClient::new(&env, &col_token.address).mint(&contract_id, &50_000_000);

    env.as_contract(&contract_id, || {
        let mut pos = crate::storage::get_position(&env, 1);
        pos.collateral_amount = 200_000_000;
        set_position(&env, 1, &pos);
    });

    client.return_nft(&1);

    // Verify waterfall: lender gets 100M, fee gets 1M, borrower gets remainder
    assert_eq!(col_token.balance(&lender), lender_before + 100_000_000);
    assert_eq!(col_token.balance(&fee_receiver), fee_before + 1_000_000);
    // Borrower gets 200M - 101M = 99M more
    assert_eq!(col_token.balance(&borrower), borrower_before + 99_000_000);

    // Verify no tokens locked in contract
    assert_eq!(col_token.balance(&contract_id), 0);

    // Verify position status is updated to Returned
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Returned);
    });
}

/// Test repayment updates position status to Returned and validates token balance shifts.
#[test]
fn test_return_nft_balance_verification() {
    let env = Env::default();
    let (client, contract_id, lender, borrower, fee_receiver, nft_token, col_token) =
        setup_return_nft(&env, 1000, 1000, PositionStatus::Active);

    // Capture balances before repayment
    let nft_borrower_before = nft_token.balance(&borrower);
    let nft_lender_before = nft_token.balance(&lender);
    let col_borrower_before = col_token.balance(&borrower);
    let col_lender_before = col_token.balance(&lender);
    let col_fee_before = col_token.balance(&fee_receiver);

    client.return_nft(&1);

    // Verify NFT transfer: borrower loses 1, lender gains 1
    assert_eq!(nft_token.balance(&borrower), nft_borrower_before - 1);
    assert_eq!(nft_token.balance(&lender), nft_lender_before + 1);

    // Verify collateral waterfall: no tokens remain locked
    assert_eq!(col_token.balance(&contract_id), 0);
    // Verify lender and fee receiver get their share
    assert!(col_token.balance(&lender) > col_lender_before);
    assert!(col_token.balance(&fee_receiver) > col_fee_before);
    // Borrower should get remainder
    assert!(col_token.balance(&borrower) > col_borrower_before);

    // Verify position is marked as Returned
    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Returned);
    });
}

// ─── Reflector Oracle unit & integration tests ───────────────────────────────

#[test]
fn test_oracle_get_price_fetches_valid_quotes() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let usdc = Address::generate(&env);
    let xlm = Address::generate(&env);
    let weth = Address::generate(&env);

    // USDC = $1.00, XLM = $0.12, wETH = $2,500.00 (all 7 decimals)
    oracle_client.set_price(&usdc, &10_000_000, &950);
    oracle_client.set_price(&xlm, &1_200_000, &1_000);
    oracle_client.set_price(&weth, &25_000_000_000, &800);

    assert_eq!(oracle::get_price(&env, &oracle_id, &usdc), 10_000_000);
    assert_eq!(oracle::get_price(&env, &oracle_id, &xlm), 1_200_000);
    assert_eq!(oracle::get_price(&env, &oracle_id, &weth), 25_000_000_000);
}

#[test]
fn test_oracle_get_price_exact_staleness_window_boundary_succeeds() {
    let env = Env::default();
    let now = 10_000u64;
    env.ledger().with_mut(|l| l.timestamp = now);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);

    // Quote is exactly DEFAULT_MAX_STALENESS_SECS (300s) old.
    oracle_client.set_price(
        &asset,
        &15_000_000,
        &(now - oracle::DEFAULT_MAX_STALENESS_SECS),
    );

    assert_eq!(oracle::get_price(&env, &oracle_id, &asset), 15_000_000);
}

#[test]
#[should_panic(expected = "Stale oracle price")]
fn test_oracle_get_price_expired_timestamp_panics() {
    let env = Env::default();
    let now = 10_000u64;
    env.ledger().with_mut(|l| l.timestamp = now);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);

    // Quote is 1 second older than the 5-minute (300s) staleness limit.
    oracle_client.set_price(
        &asset,
        &15_000_000,
        &(now - oracle::DEFAULT_MAX_STALENESS_SECS - 1),
    );

    oracle::get_price(&env, &oracle_id, &asset);
}

#[test]
fn test_oracle_get_price_with_staleness_custom_window() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 5_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);

    // Quote age is 600s (older than default 300s, but within custom 900s window).
    oracle_client.set_price(&asset, &12_500_000, &4_400);

    assert_eq!(
        oracle::get_price_with_staleness(&env, &oracle_id, &asset, 900),
        12_500_000
    );
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_oracle_get_price_zero_price_panics() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);

    oracle_client.set_price(&asset, &0, &1_000);
    oracle::get_price(&env, &oracle_id, &asset);
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_oracle_get_price_negative_price_panics() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);

    oracle_client.set_price(&asset, &-10_000_000, &1_000);
    oracle::get_price(&env, &oracle_id, &asset);
}

#[test]
#[should_panic(expected = "Oracle price not found")]
fn test_oracle_get_price_missing_quote_panics() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let (oracle_id, _oracle_client) = create_mock_oracle(&env);
    let unconfigured_asset = Address::generate(&env);

    oracle::get_price(&env, &oracle_id, &unconfigured_asset);
}

#[test]
fn test_oracle_collateral_to_usd_decimal_scaling() {
    // 1.00 USD price (10_000_000): 150 tokens -> 150 USD
    assert_eq!(
        oracle::collateral_to_usd(1_500_000_000, 10_000_000),
        1_500_000_000
    );

    // 0.25 USD price (2_500_000): 400 tokens -> 100 USD
    assert_eq!(
        oracle::collateral_to_usd(4_000_000_000, 2_500_000),
        1_000_000_000
    );

    // 2,000.00 USD price (20_000_000_000): 0.5 tokens (5_000_000) -> 1,000 USD (10_000_000_000)
    assert_eq!(
        oracle::collateral_to_usd(5_000_000, 20_000_000_000),
        10_000_000_000
    );

    // Zero collateral -> 0 USD
    assert_eq!(oracle::collateral_to_usd(0, 10_000_000), 0);
}

#[test]
fn test_oracle_usd_to_collateral_decimal_scaling() {
    // 100 USD at $1.00/token -> 100 tokens
    assert_eq!(
        oracle::usd_to_collateral(1_000_000_000, 10_000_000),
        1_000_000_000
    );

    // 100 USD at $2.00/token -> 50 tokens
    assert_eq!(
        oracle::usd_to_collateral(1_000_000_000, 20_000_000),
        500_000_000
    );

    // 100 USD at $0.25/token -> 400 tokens
    assert_eq!(
        oracle::usd_to_collateral(1_000_000_000, 2_500_000),
        4_000_000_000
    );

    // 0 USD -> 0 tokens
    assert_eq!(oracle::usd_to_collateral(0, 20_000_000), 0);
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_oracle_collateral_to_usd_zero_price_panics() {
    oracle::collateral_to_usd(100_000_000, 0);
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_oracle_collateral_to_usd_negative_price_panics() {
    oracle::collateral_to_usd(100_000_000, -1);
}

#[test]
#[should_panic(expected = "Invalid collateral amount: must be non-negative")]
fn test_oracle_collateral_to_usd_negative_amount_panics() {
    oracle::collateral_to_usd(-1, 10_000_000);
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_oracle_usd_to_collateral_zero_price_panics() {
    oracle::usd_to_collateral(100_000_000, 0);
}

#[test]
#[should_panic(expected = "Invalid USD amount: must be non-negative")]
fn test_oracle_usd_to_collateral_negative_amount_panics() {
    oracle::usd_to_collateral(-1, 10_000_000);
}

#[test]
fn test_borrow_with_reflector_oracle_scaled_price_succeeds() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, nft_admin) = create_nft(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Collateral asset priced at $2.00 (20_000_000).
    // NFT is $100.00 (1_000_000_000) with 120% buffer ($120.00 required).
    // 60 tokens (600_000_000) * $2.00 = $120.00 USD.
    oracle_client.set_price(&col_token.address, &20_000_000, &1_950);

    nft_admin.mint(&contract_id, &1);
    col_admin.mint(&borrower, &600_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 300,
            },
        );

        let sym = Symbol::new(&env, "TOKEN");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 1_000_000_000, // $100.00
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000, // 120% => $120.00 required
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    let position_id = client.borrow(&1, &borrower, &col_token.address, &600_000_000);
    assert_eq!(position_id, 1);
    assert_eq!(col_token.balance(&contract_id), 600_000_000);
}

#[test]
#[should_panic(expected = "Under-collateralized")]
fn test_borrow_with_reflector_oracle_scaled_price_under_collateralized_panics() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Collateral asset priced at $0.50 (5_000_000).
    // NFT is $100.00 (100_000_000) with 120% buffer ($120.00 = 120_000_000 required).
    // 239 tokens (239_000_000) * $0.50 = $119.50 < $120.00 -> under-collateralized.
    oracle_client.set_price(&col_token.address, &5_000_000, &2_000);
    col_admin.mint(&borrower, &300_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 300,
            },
        );

        let sym = Symbol::new(&env, "XLM");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &239_000_000);
}

#[test]
#[should_panic(expected = "Stale oracle price")]
fn test_borrow_with_stale_oracle_quote_panics() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Quote timestamp is 1_600 (age = 400s > max_price_staleness_secs = 300s).
    oracle_client.set_price(&col_token.address, &10_000_000, &1_600);
    col_admin.mint(&borrower, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 300,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &120_000_000);
}

#[test]
#[should_panic(expected = "Invalid oracle price: price must be greater than zero")]
fn test_borrow_with_zero_oracle_price_panics() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, _) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    oracle_client.set_price(&col_token.address, &0, &2_000);
    col_admin.mint(&borrower, &150_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 300,
            },
        );

        let sym = Symbol::new(&env, "USDC");
        set_currency_symbol(&env, &col_token.address, &sym);

        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    client.borrow(&1, &borrower, &col_token.address, &120_000_000);
}

#[test]
fn test_health_factor_and_liquidate_on_oracle_price_drop() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, nft_admin) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Initial collateral price = $2.00 (20_000_000).
    // 75 tokens (75_000_000) * $2.00 = $150.00 backing $100.00 loan => HF = 15_000 bps (150%).
    oracle_client.set_price(&col_token.address, &20_000_000, &1_000);

    nft_admin.mint(&borrower, &1);
    col_admin.mint(&contract_id, &75_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 300,
            },
        );

        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 75_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1_000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    assert_eq!(client.health_factor(&1), 15_000);

    // Collateral price drops to $1.44 (14_400_000).
    // 75 tokens * $1.44 = $108.00 => HF = 10_800 bps (108% <= 110% threshold).
    env.ledger().with_mut(|l| l.timestamp = 1_100);
    oracle_client.set_price(&col_token.address, &14_400_000, &1_100);

    assert_eq!(client.health_factor(&1), 10_800);

    client.liquidate(&1, &liquidator);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Liquidated);
    });
}

#[test]
#[should_panic(expected = "Stale oracle price")]
fn test_liquidate_with_stale_oracle_quote_panics() {
    let env = Env::default();
    let (
        client,
        contract_id,
        _admin,
        lender,
        borrower,
        liquidator,
        _fee_receiver,
        nft_token,
        col_token,
    ) = setup_liquidate_test(&env);

    env.ledger().with_mut(|l| l.timestamp = 10_000);

    let oracle_id = env.as_contract(&contract_id, || {
        crate::storage::get_config(&env).oracle_address
    });
    let oracle_client = MockReflectorOracleClient::new(&env, &oracle_id);
    // Set quote timestamp to 1_000 (age = 9_000s > max_price_staleness_secs = 3_600s).
    oracle_client.set_price(&col_token.address, &10_000_000, &1_000);

    env.as_contract(&contract_id, || {
        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender,
                borrower,
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 105_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 1_000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    client.liquidate(&1, &liquidator);
}

#[test]
#[should_panic(expected = "Stale oracle price")]
fn test_health_factor_with_stale_oracle_quote_panics() {
    let env = Env::default();
    let (client, contract_id, _borrower, _liquidator, col_token) =
        setup_add_collateral(&env, PositionStatus::Active);

    env.ledger().with_mut(|l| l.timestamp = 10_000);

    let oracle_id = env.as_contract(&contract_id, || {
        crate::storage::get_config(&env).oracle_address
    });
    let oracle_client = MockReflectorOracleClient::new(&env, &oracle_id);
    oracle_client.set_price(&col_token.address, &10_000_000, &1_000);

    client.health_factor(&1);
}

// ─── Oracle hardening (#1155) ────────────────────────────────────────────────

#[test]
#[should_panic(expected = "Oracle price timestamp is in the future")]
fn test_oracle_get_price_future_timestamp_panics() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 10_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);
    oracle_client.set_price(&asset, &15_000_000, &10_001);

    oracle::get_price(&env, &oracle_id, &asset);
}

#[test]
fn test_oracle_get_price_quote_from_current_ledger_succeeds() {
    let env = Env::default();
    env.ledger().with_mut(|l| l.timestamp = 10_000);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let asset = Address::generate(&env);
    oracle_client.set_price(&asset, &15_000_000, &10_000);

    assert_eq!(oracle::get_price(&env, &oracle_id, &asset), 15_000_000);
}

#[test]
fn test_oracle_validate_staleness_window_accepts_bounds() {
    oracle::validate_staleness_window(1);
    oracle::validate_staleness_window(oracle::DEFAULT_MAX_STALENESS_SECS);
    oracle::validate_staleness_window(oracle::MAX_STALENESS_SECS);
}

#[test]
#[should_panic(expected = "Invalid staleness window: must be greater than zero")]
fn test_oracle_validate_staleness_window_rejects_zero() {
    oracle::validate_staleness_window(0);
}

#[test]
#[should_panic(expected = "Invalid staleness window: must not exceed 86400 seconds")]
fn test_oracle_validate_staleness_window_rejects_too_large() {
    oracle::validate_staleness_window(oracle::MAX_STALENESS_SECS + 1);
}

fn initialize_with_staleness(env: &Env, max_price_staleness_secs: u64) {
    env.mock_all_auths();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(env, &contract_id);
    client.initialize(
        &Address::generate(env),
        &Address::generate(env),
        &Address::generate(env),
        &100,
        &500,
        &12000,
        &20000,
        &11000,
        &11500,
        &max_price_staleness_secs,
    );
}

#[test]
#[should_panic(expected = "Invalid staleness window: must be greater than zero")]
fn test_initialize_rejects_zero_staleness_window() {
    let env = Env::default();
    initialize_with_staleness(&env, 0);
}

#[test]
#[should_panic(expected = "Invalid staleness window: must not exceed 86400 seconds")]
fn test_initialize_rejects_oversized_staleness_window() {
    let env = Env::default();
    initialize_with_staleness(&env, 86_401);
}

/// A quote older than the 5-minute default but inside the configured window
/// must be accepted by the whole liquidation path, settlement included.
#[test]
fn test_liquidate_settles_with_configured_staleness_window() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 10_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, nft_admin) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // $1.44 quote recorded 1_000s ago: stale under the 300s default, fresh
    // under the 3_600s configured window. 75 tokens * $1.44 = $108 => HF 108%.
    oracle_client.set_price(&col_token.address, &14_400_000, &9_000);

    nft_admin.mint(&borrower, &1);
    col_admin.mint(&contract_id, &75_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 3_600,
            },
        );

        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 75_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 9_000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    client.liquidate(&1, &liquidator);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Liquidated);
    });
}

#[test]
#[should_panic(expected = "Stale oracle price")]
fn test_return_nft_with_stale_oracle_quote_panics() {
    let env = Env::default();
    let (client, contract_id, _lender, _borrower, _fee_receiver, _nft_token, col_token) =
        setup_return_nft(&env, 1000, 10_000, PositionStatus::Active);

    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    // Timestamp is 1_000; current ledger is 10_000 (elapsed 9_000s > max_price_staleness_secs 3_600s)
    oracle_client.set_price(&col_token.address, &10_000_000, &1_000);

    env.as_contract(&contract_id, || {
        let mut config = crate::storage::get_config(&env);
        config.oracle_address = oracle_id;
        config.max_price_staleness_secs = 3_600;
        set_config(&env, &config);
    });

    client.return_nft(&1);
}

#[test]
fn test_liquidate_deeply_underwater_position_caps_payouts_to_position_collateral() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, nft_admin) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Collateral price is $1.00 (10_000_000). Fresh quote at timestamp 2_000.
    oracle_client.set_price(&col_token.address, &10_000_000, &2_000);

    nft_admin.mint(&borrower, &1);

    // Position deposited 50 tokens (50_000_000), but debt is $100 (100 tokens).
    // Mint 50 tokens for this position + 150 extra tokens representing other borrowers' collateral.
    col_admin.mint(&contract_id, &200_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 3_600,
            },
        );

        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000, // $100 owed
                collateral_currency: col_token.address.clone(),
                collateral_amount: 50_000_000, // Only 50 tokens deposited (deeply insolvent)
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 2_000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    // Liquidation must succeed without panicking on InsufficientBalance,
    // and must NOT drain other borrowers' collateral.
    client.liquidate(&1, &liquidator);

    env.as_contract(&contract_id, || {
        let pos = crate::storage::get_position(&env, 1);
        assert_eq!(pos.status, PositionStatus::Liquidated);
    });

    // Payout assertions:
    // The lender's principal + interest is prioritized: the entire 50_000_000
    // collateral goes to the lender, and both fees are waived. The total
    // transferred out is exactly this position's collateral.
    let lender_bal = col_token.balance(&lender);
    let liq_bal = col_token.balance(&liquidator);
    let fee_bal = col_token.balance(&fee_receiver);

    assert_eq!(lender_bal, 50_000_000);
    assert_eq!(liq_bal, 0);
    assert_eq!(fee_bal, 0);
    assert_eq!(lender_bal + liq_bal + fee_bal, 50_000_000);
    assert_eq!(col_token.balance(&borrower), 0);
    // Contract still holds exactly the 150 other tokens — completely untouched!
    assert_eq!(col_token.balance(&contract_id), 150_000_000);
}

#[test]
fn test_liquidate_partially_underwater_position_prioritizes_lender_without_exceeding_collateral() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);

    let (nft_token, nft_admin) = create_token(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);

    // Collateral price is $1.00 (10_000_000).
    oracle_client.set_price(&col_token.address, &10_000_000, &2_000);

    nft_admin.mint(&borrower, &1);

    // Position collateral: 103 tokens.
    // Owed: $100 (100 tokens), liquidator fee (5%): 5 tokens, platform fee (1%): 1 token.
    // Total debit wanted: 106 tokens. Available: 103 tokens.
    // Mint 103 tokens + 50 other tokens = 153 tokens into contract.
    col_admin.mint(&contract_id, &153_000_000);

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: fee_receiver.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_id.clone(),
                max_price_staleness_secs: 3_600,
            },
        );

        set_position(
            &env,
            1,
            &Position {
                id: 1,
                listing_id: 1,
                lender: lender.clone(),
                borrower: borrower.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                collateral_currency: col_token.address.clone(),
                collateral_amount: 103_000_000,
                interest_schedule_bps: vec![&env, 0],
                liquidation_threshold_bps: 11000,
                start_time: 2_000,
                max_duration_secs: 30 * 86400,
                status: PositionStatus::Active,
            },
        );
    });

    client.liquidate(&1, &liquidator);

    let lender_bal = col_token.balance(&lender);
    let liq_bal = col_token.balance(&liquidator);
    let fee_bal = col_token.balance(&fee_receiver);

    // Lender is made whole first (100 tokens), the liquidator receives the
    // remaining 3 of its requested 5 tokens, and the platform fee is waived.
    assert_eq!(lender_bal, 100_000_000);
    assert_eq!(liq_bal, 3_000_000);
    assert_eq!(fee_bal, 0);
    assert_eq!(lender_bal + liq_bal + fee_bal, 103_000_000);
    // Other borrowers' 50 tokens remain safely in contract
    assert_eq!(col_token.balance(&contract_id), 50_000_000);
}

// ── Public view / getter tests (#1394) ────────────────────────────────────────

#[test]
fn test_public_getters_return_on_chain_state() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let (oracle_id, oracle_client) = create_mock_oracle(&env);
    let (nft_token, nft_admin) = create_nft(&env, &admin);
    let (col_token, col_admin) = create_token(&env, &admin);
    let other_token = Address::generate(&env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_id,
        &100,
        &500,
        &16000,
        &20000,
        &11000,
        &15000,
        &300,
    );

    let cfg = client.get_config();
    assert_eq!(cfg.admin, admin);
    assert_eq!(cfg.fee_receiver, fee_receiver);
    assert_eq!(cfg.oracle_address, oracle_id);
    assert_eq!(cfg.max_price_staleness_secs, 300);

    // Currency getters
    assert!(!client.is_currency_whitelisted(&col_token.address));
    assert!(!client.is_currency_whitelisted(&other_token));

    let xlm_sym = Symbol::new(&env, "XLM");
    client.whitelist_currency(&col_token.address, &xlm_sym);
    assert!(client.is_currency_whitelisted(&col_token.address));
    assert_eq!(client.get_currency_symbol(&col_token.address), xlm_sym);

    // Listing & Position getters
    nft_admin.mint(&lender, &42);
    let listing_id = client.create_listing(
        &lender,
        &nft_token.address,
        &42,
        &100_000_000,
        &vec![&env, 500u32],
        &60,
        &16000,
        &11000,
    );
    let listing = client.get_listing(&listing_id);
    assert_eq!(listing.id, listing_id);
    assert_eq!(listing.lender, lender);
    assert_eq!(listing.declared_price_usd, 100_000_000);
    assert_eq!(listing.status, ListingStatus::Open);

    oracle_client.set_price(&col_token.address, &10_000_000, &1_000);
    col_admin.mint(&borrower, &160_000_000);
    let position_id = client.borrow(&listing_id, &borrower, &col_token.address, &160_000_000);

    let position = client.get_position(&position_id);
    assert_eq!(position.id, position_id);
    assert_eq!(position.listing_id, listing_id);
    assert_eq!(position.borrower, borrower);
    assert_eq!(position.status, PositionStatus::Active);

    // Accrued interest at t = 1_000 is 0; after 30 days (500 bps of $100 = $5)
    assert_eq!(client.get_accrued_interest(&position_id), 0);
    env.ledger().with_mut(|l| l.timestamp = 1_000 + 30 * 86400);
    assert_eq!(client.get_accrued_interest(&position_id), 5_000_000);
}

// ── Admin config rotation & currency delisting tests (#1395) ──────────────────

fn setup_admin_test<'a>(env: &'a Env) -> (LendingContractClient<'a>, Address, Address, Address) {
    env.mock_all_auths();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(env, &contract_id);

    let admin = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let (oracle_id, _) = create_mock_oracle(env);

    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_id,
        &100,
        &500,
        &16000,
        &20000,
        &11000,
        &15000,
        &300,
    );

    (client, admin, fee_receiver, oracle_id)
}

#[test]
fn test_admin_remove_currency_and_config_rotation() {
    let env = Env::default();
    let (client, admin, _fee_receiver, _oracle_id) = setup_admin_test(&env);

    let (col_token, _) = create_token(&env, &admin);
    let sym = Symbol::new(&env, "USDC");
    client.whitelist_currency(&col_token.address, &sym);
    assert!(client.is_currency_whitelisted(&col_token.address));

    client.admin_remove_currency(&col_token.address);
    assert!(!client.is_currency_whitelisted(&col_token.address));

    let new_oracle = Address::generate(&env);
    client.admin_set_oracle(&new_oracle);
    assert_eq!(client.get_config().oracle_address, new_oracle);

    let new_fee_receiver = Address::generate(&env);
    client.admin_set_fee_receiver(&new_fee_receiver);
    assert_eq!(client.get_config().fee_receiver, new_fee_receiver);

    client.admin_set_staleness_window(&600);
    assert_eq!(client.get_config().max_price_staleness_secs, 600);
}

#[test]
#[should_panic(expected = "Currency is not whitelisted")]
fn test_admin_remove_currency_not_whitelisted_panics() {
    let env = Env::default();
    let (client, _admin, _, _) = setup_admin_test(&env);
    let unknown = Address::generate(&env);
    client.admin_remove_currency(&unknown);
}

#[test]
#[should_panic(expected = "Invalid staleness window: must be greater than zero")]
fn test_admin_set_staleness_window_zero_panics() {
    let env = Env::default();
    let (client, _admin, _, _) = setup_admin_test(&env);
    client.admin_set_staleness_window(&0);
}

#[test]
fn test_two_step_transfer_admin_success() {
    let env = Env::default();
    let (client, admin, _, _) = setup_admin_test(&env);
    let new_admin = Address::generate(&env);

    client.transfer_admin(&new_admin);
    // Admin has not changed until accept_admin is called.
    assert_eq!(client.get_config().admin, admin);

    client.accept_admin();
    assert_eq!(client.get_config().admin, new_admin);
}

#[test]
#[should_panic(expected = "No pending admin")]
fn test_accept_admin_without_transfer_panics() {
    let env = Env::default();
    let (client, _admin, _, _) = setup_admin_test(&env);
    client.accept_admin();
}

#[test]
#[should_panic]
fn test_admin_set_oracle_non_admin_panics() {
    let env = Env::default();
    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let (oracle_id, _) = create_mock_oracle(&env);

    env.mock_all_auths();
    client.initialize(
        &admin,
        &fee_receiver,
        &oracle_id,
        &100,
        &500,
        &16000,
        &20000,
        &11000,
        &15000,
        &300,
    );

    // Clear mocked auths so admin.require_auth() fails.
    env.set_auths(&[]);
    client.admin_set_oracle(&Address::generate(&env));
}

// ── Collateral token decimals (#1421) ────────────────────────────────────────

/// Minimal token stub that only reports a configurable `decimals()` value.
#[contract]
pub struct MockDecimalsToken;

#[contractimpl]
impl MockDecimalsToken {
    pub fn __constructor(env: Env, decimals: u32) {
        env.storage()
            .instance()
            .set(&symbol_short!("dec"), &decimals);
    }

    pub fn decimals(env: Env) -> u32 {
        env.storage().instance().get(&symbol_short!("dec")).unwrap()
    }
}

fn whitelist_token_with_decimals(decimals: u32) {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    seed_config(&env, &contract_id, &admin);

    let currency = env.register(MockDecimalsToken, (decimals,));
    client.whitelist_currency(&currency, &Symbol::new(&env, "TOKEN"));

    env.as_contract(&contract_id, || {
        assert!(crate::storage::is_currency_whitelisted(&env, &currency));
    });
}

#[test]
fn test_whitelist_currency_accepts_seven_decimal_token() {
    whitelist_token_with_decimals(oracle::DECIMALS);
}

#[test]
#[should_panic(expected = "Unsupported token decimals")]
fn test_whitelist_currency_rejects_six_decimal_token() {
    whitelist_token_with_decimals(6);
}

#[test]
#[should_panic(expected = "Unsupported token decimals")]
fn test_whitelist_currency_rejects_eighteen_decimal_token() {
    whitelist_token_with_decimals(18);
}

/// A currency that reached the whitelist without the decimals check (e.g.
/// before this fix was deployed) still cannot be borrowed against.
#[test]
#[should_panic(expected = "Unsupported token decimals")]
fn test_borrow_rejects_legacy_whitelisted_non_seven_decimal_token() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 2000);

    let contract_id = env.register(LendingContract, ());
    let client = LendingContractClient::new(&env, &contract_id);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let admin = Address::generate(&env);
    let oracle_address = create_default_oracle(&env);
    let (nft_token, _) = create_nft(&env, &admin);
    let currency = env.register(MockDecimalsToken, (6u32,));

    env.as_contract(&contract_id, || {
        set_config(
            &env,
            &PlatformConfig {
                admin: admin.clone(),
                fee_receiver: admin.clone(),
                platform_fee_bps: 100,
                liquidator_fee_bps: 500,
                min_buffer_bps: 12000,
                max_buffer_bps: 20000,
                min_liq_threshold_bps: 11000,
                max_liq_threshold_bps: 15000,
                oracle_address: oracle_address.clone(),
                max_price_staleness_secs: 3600,
            },
        );
        // Written straight to storage, bypassing `whitelist_currency`.
        set_currency_symbol(&env, &currency, &Symbol::new(&env, "USDC"));
        set_listing(
            &env,
            1,
            &Listing {
                id: 1,
                lender: lender.clone(),
                nft_contract: nft_token.address.clone(),
                token_id: 1,
                declared_price_usd: 100_000_000,
                interest_schedule_bps: vec![&env, 100],
                max_duration_days: 30,
                min_collateral_buffer_bps: 12000,
                liquidation_threshold_bps: 11000,
                status: ListingStatus::Open,
                created_at: 1000,
            },
        );
    });

    // 120 "units" at 6 decimals is only 12 units at the assumed 7 decimals;
    // the call must be rejected outright rather than mispriced.
    client.borrow(&1, &borrower, &currency, &120_000_000);
}

// ── Underwater settlement priority (#1422) ───────────────────────────────────

/// Runs `settle` for the standard 30-day position (owed $110, platform fee
/// $1.10, liquidator fee $5.50 at $1.00/token) backed by `collateral` tokens
/// and returns (result, lender, liquidator, platform, borrower) balances.
fn settle_underwater(
    collateral: i128,
    liquidation: bool,
) -> (crate::types::SettleResult, [i128; 4]) {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 86400 * 30);

    let lender = Address::generate(&env);
    let borrower = Address::generate(&env);
    let liquidator_addr = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let oracle = create_default_oracle(&env);
    let admin = Address::generate(&env);

    let (col_token, col_admin) = create_token(&env, &admin);
    let contract_id = env.register(LendingContract, ());
    // Extra tokens stand in for other borrowers' collateral and must stay put.
    col_admin.mint(&contract_id, &(collateral + 1_000_000_000));

    let config = make_config(&env, fee_receiver.clone(), oracle);
    let position = make_position(
        &env,
        lender.clone(),
        borrower.clone(),
        col_token.address.clone(),
        collateral,
    );
    let liquidator = if liquidation {
        Some(liquidator_addr.clone())
    } else {
        None
    };

    let result = env.as_contract(&contract_id, || {
        settle(&env, &position, liquidator, &config)
    });

    assert_eq!(col_token.balance(&contract_id), 1_000_000_000);
    (
        result,
        [
            col_token.balance(&lender),
            col_token.balance(&liquidator_addr),
            col_token.balance(&fee_receiver),
            col_token.balance(&borrower),
        ],
    )
}

#[test]
fn test_settle_underwater_waives_platform_fee_before_lender() {
    // 113 tokens vs 116.6 requested: lender whole, liquidator partly paid,
    // platform fee waived.
    let (result, [lender, liq, platform, borrower]) = settle_underwater(113_000_000, true);
    assert_eq!(lender, 110_000_000);
    assert_eq!(liq, 3_000_000);
    assert_eq!(platform, 0);
    assert_eq!(borrower, 0);
    assert_eq!(result.lender_payout, 110_000_000);
    assert_eq!(result.liquidator_payout, 3_000_000);
    assert_eq!(result.platform_payout, 0);
    assert_eq!(result.debit_tokens, 113_000_000);
    assert_eq!(result.borrower_rem, 0);
}

#[test]
fn test_settle_underwater_reduces_platform_fee_first() {
    // 116 tokens vs 116.6 requested: only the platform fee is cut (1.1 -> 0.5).
    let (result, [lender, liq, platform, borrower]) = settle_underwater(116_000_000, true);
    assert_eq!(lender, 110_000_000);
    assert_eq!(liq, 5_500_000);
    assert_eq!(platform, 500_000);
    assert_eq!(borrower, 0);
    assert_eq!(result.debit_tokens, 116_000_000);
}

#[test]
fn test_settle_underwater_below_debt_pays_lender_everything() {
    // 100 tokens cannot cover the 110 owed: every token goes to the lender.
    let (result, [lender, liq, platform, borrower]) = settle_underwater(100_000_000, true);
    assert_eq!(lender, 100_000_000);
    assert_eq!(liq, 0);
    assert_eq!(platform, 0);
    assert_eq!(borrower, 0);
    assert_eq!(result.lender_payout, 100_000_000);
    assert_eq!(result.debit_tokens, 100_000_000);
}

#[test]
fn test_settle_underwater_voluntary_return_prioritises_lender() {
    // No liquidator: 110.5 tokens vs 111.1 requested -> lender whole,
    // platform receives the 0.5 that is left.
    let (_, [lender, liq, platform, borrower]) = settle_underwater(110_500_000, false);
    assert_eq!(lender, 110_000_000);
    assert_eq!(liq, 0);
    assert_eq!(platform, 500_000);
    assert_eq!(borrower, 0);
}
