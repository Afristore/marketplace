#![cfg(test)]

//tests

extern crate std;

mod mock_nft {
    use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};

    #[contracttype]
    enum DataKey {
        Owner(u64),
    }

    #[contract]
    pub struct MockNft;

    #[contractimpl]
    impl MockNft {
        pub fn mint(env: Env, to: Address, token_id: u64) {
            env.storage()
                .persistent()
                .set(&DataKey::Owner(token_id), &to);
        }

        pub fn transfer(env: Env, from: Address, to: Address, token_id: u64) {
            let owner: Address = env
                .storage()
                .persistent()
                .get(&DataKey::Owner(token_id))
                .expect("token not minted");
            if owner != from {
                panic!("not owner");
            }
            env.storage()
                .persistent()
                .set(&DataKey::Owner(token_id), &to);
        }

        pub fn transfer_from(
            env: Env,
            _spender: Address,
            from: Address,
            to: Address,
            token_id: u64,
        ) {
            let owner: Address = env
                .storage()
                .persistent()
                .get(&DataKey::Owner(token_id))
                .expect("token not minted");
            if owner != from {
                panic!("not owner");
            }
            env.storage()
                .persistent()
                .set(&DataKey::Owner(token_id), &to);
        }

        pub fn owner_of(env: Env, token_id: u64) -> Address {
            env.storage()
                .persistent()
                .get(&DataKey::Owner(token_id))
                .expect("token not minted")
        }
    }
}

use soroban_sdk::{
    testutils::{Address as _, Ledger, LedgerInfo, MockAuth, MockAuthInvoke},
    token::{StellarAssetClient, TokenClient},
    xdr::{ScErrorCode, ScErrorType},
    Address, Env, IntoVal, Symbol,
};

use crate::contract::NftStakingClient;
use crate::StakingError;

fn setup() -> (Env, NftStakingClient<'static>, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let nft = Address::generate(&env);
    let reward_token = Address::generate(&env);

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    staking.init(&admin, &nft, &reward_token, &1_000_000i128);

    (env, staking, admin, user1, user2)
}

fn setup_with_mock() -> (Env, NftStakingClient<'static>, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let collection = env.register_contract(None, mock_nft::MockNft);
    let reward_token = Address::generate(&env);

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    staking.init(&admin, &collection, &reward_token, &1_000_000i128);

    (env, staking, user, collection, admin)
}

fn mint_token(env: &Env, collection: &Address, to: &Address, token_id: u64) {
    env.invoke_contract::<()>(
        collection,
        &soroban_sdk::Symbol::new(env, "mint"),
        soroban_sdk::vec![env, to.clone().into_val(env), token_id.into_val(env),],
    );
}

/// Emission rate used by the claim-rewards setup below: reward-token units paid
/// out per second staked, per NFT position.
const REWARD_RATE: i128 = 1_000_000;

// Explicit nft-staking coverage for issues #826, #827, #828, and #830.

#[test]
fn test_get_reward_token_returns_initialized_asset() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let collection = Address::generate(&env);
    let reward_token = Address::generate(&env);
    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    staking.init(&admin, &collection, &reward_token, &7_500i128);

    assert_eq!(
        staking.get_reward_token(),
        reward_token,
        "get_reward_token must return the asset configured at initialization"
    );
}

#[test]
fn test_get_reward_token_reverts_before_initialization() {
    let env = Env::default();
    env.mock_all_auths();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    let err = staking.try_get_reward_token().unwrap_err().unwrap();
    assert_eq!(err, StakingError::NotInitialized.into());
}

#[test]
fn test_get_reward_rate_returns_initialized_rate() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let collection = Address::generate(&env);
    let reward_token = Address::generate(&env);
    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);
    let configured_rate = 42_000i128;

    staking.init(&admin, &collection, &reward_token, &configured_rate);

    assert_eq!(
        staking.get_reward_rate(),
        configured_rate,
        "get_reward_rate must expose the configured rewards-per-second value"
    );
}

#[test]
fn test_get_reward_rate_reverts_before_initialization() {
    let env = Env::default();
    env.mock_all_auths();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    let err = staking.try_get_reward_rate().unwrap_err().unwrap();
    assert_eq!(err, StakingError::NotInitialized.into());
}

#[test]
fn test_set_paused_blocks_and_restores_staking() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);

    staking.set_paused(&true);
    assert!(
        staking.is_paused(),
        "set_paused(true) must enable pause state"
    );

    let err = staking
        .try_stake_erc721(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::ContractPaused.into());
    assert_eq!(
        staking.total_staked(),
        0,
        "paused stake attempts must not mutate total staked"
    );

    staking.set_paused(&false);
    assert!(
        !staking.is_paused(),
        "set_paused(false) must clear pause state"
    );

    staking.stake_erc721(&user, &collection, &0);
    assert_eq!(staking.total_staked(), 1);
}

#[test]
fn test_stake_erc721_records_position_and_custodies_token() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    let pos = staking
        .get_staked_position(&user, &collection, &0)
        .expect("stake_erc721 must persist a position");

    assert_eq!(pos.owner, user);
    assert_eq!(pos.token_address, collection);
    assert_eq!(pos.token_id, 0);
    assert_eq!(staking.total_staked(), 1);

    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(
        owner, staking.address,
        "stake_erc721 must transfer NFT custody to the staking contract"
    );
}

#[test]
fn test_stake_erc721_rejects_duplicate_position() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    let err = staking
        .try_stake_erc721(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::AlreadyStaked.into());
    assert_eq!(
        staking.total_staked(),
        1,
        "duplicate stake attempts must not increment total staked"
    );
}

#[test]
fn test_stake_erc721_rejects_non_pool_collection() {
    let (env, staking, user, collection, _admin) = setup_with_mock();
    let wrong_collection = Address::generate(&env);

    mint_token(&env, &collection, &user, 0);

    let err = staking
        .try_stake_erc721(&user, &wrong_collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidToken.into());
    assert_eq!(staking.total_staked(), 0);
}

/// Setup variant for exercising `claim_rewards`, which actually moves reward
/// tokens. Unlike `setup_with_mock`, the reward token is a real Stellar Asset
/// Contract (so `balance`/`transfer` work) and the staking contract is pre-funded
/// so payouts don't hit `InsufficientRewardBalance`. Returns the reward-token
/// client so tests can assert on-chain balances directly.
fn setup_for_claim() -> (
    Env,
    NftStakingClient<'static>,
    Address,              // user
    Address,              // NFT collection (MockNft)
    TokenClient<'static>, // reward token
) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let token_admin = Address::generate(&env);

    let collection = env.register_contract(None, mock_nft::MockNft);

    // Real SAC reward token so the staking contract can hold and transfer a balance.
    let reward_token = env
        .register_stellar_asset_contract_v2(token_admin)
        .address();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    staking.init(&admin, &collection, &reward_token, &REWARD_RATE);

    // Fund the staking contract generously so reward transfers succeed.
    StellarAssetClient::new(&env, &reward_token).mint(&staking_id, &1_000_000_000_000_i128);

    let reward_client = TokenClient::new(&env, &reward_token);

    (env, staking, user, collection, reward_client)
}

#[test]
fn test_stake_and_get_position() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);
    let pos = staking.get_staked_position(&user, &collection, &0);
    assert!(pos.is_some());
    let p = pos.unwrap();
    assert_eq!(p.owner, user);
    assert_eq!(p.token_id, 0);
}

#[test]
fn test_pause_unpause() {
    let (_env, staking, _user, _collection, _admin) = setup_with_mock();

    assert!(!staking.is_paused());
    staking.set_paused(&true);
    assert!(staking.is_paused());
    staking.set_paused(&false);
    assert!(!staking.is_paused());
}

#[test]
fn test_total_staked() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    mint_token(&env, &collection, &user, 1);

    assert_eq!(staking.total_staked(), 0);
    staking.stake(&user, &collection, &0);
    assert_eq!(staking.total_staked(), 1);
    staking.stake(&user, &collection, &1);
    assert_eq!(staking.total_staked(), 2);
}

#[test]
fn test_multiple_stakes_per_user() {
    let (env, staking, user, collection1, _admin) = setup_with_mock();

    mint_token(&env, &collection1, &user, 0);
    mint_token(&env, &collection1, &user, 1);
    staking.stake(&user, &collection1, &0);
    staking.stake(&user, &collection1, &1);

    let stakes = staking.get_user_stakes(&user);
    assert_eq!(stakes.len(), 2);
}

#[test]
fn test_calculate_rewards() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);

    env.ledger().set(LedgerInfo {
        timestamp: 1000,
        protocol_version: 25,
        sequence_number: 1,
        network_id: Default::default(),
        base_reserve: 10,
        min_persistent_entry_ttl: 200_000,
        min_temp_entry_ttl: 200_000,
        max_entry_ttl: 500_000,
    });

    staking.stake(&user, &collection, &0);

    env.ledger().set(LedgerInfo {
        timestamp: 3000,
        protocol_version: 25,
        sequence_number: 2,
        network_id: Default::default(),
        base_reserve: 10,
        min_persistent_entry_ttl: 200_000,
        min_temp_entry_ttl: 200_000,
        max_entry_ttl: 500_000,
    });

    let rewards = staking.calculate_rewards(&user);
    assert!(rewards > 0);
}

#[test]
fn test_get_user_stakes_empty() {
    let (_env, staking, user, _collection, _admin) = setup_with_mock();

    let positions = staking.get_user_stakes(&user);
    assert_eq!(positions.len(), 0);
}

#[test]
fn test_unstake_returns_nft() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);
    staking.unstake(&user, &collection, &0);

    let pos = staking.get_staked_position(&user, &collection, &0);
    assert!(pos.is_none());
}

#[test]
fn test_stake_fails_when_not_owner() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    let non_owner = Address::generate(&env);

    // Mint token 0 to user (the legitimate owner)
    mint_token(&env, &collection, &user, 0);

    // Non-owner attempts to stake token 0 — should panic via transfer ownership check
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        staking.stake(&non_owner, &collection, &0);
    }));
    assert!(result.is_err(), "non-owner staking must panic");

    // Verify no staking record was created for non-owner
    let pos = staking.get_staked_position(&non_owner, &collection, &0);
    assert!(pos.is_none());

    // Verify total staked count remains unchanged
    assert_eq!(staking.total_staked(), 0);

    // Verify token ownership unchanged (still owned by user)
    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user, "token should still belong to original owner");
}

// ── claim_rewards: proportional reward calculation (issue #554) ──────────────

/// Primary case: rewards are linear in time staked × rate.
///
/// The contract's formula (contract.rs:333-377) is:
///   claimable = rewards_earned + (now - staked_at) * rewards_per_second
/// with no integer division, so the payout is an exact product. We stake at a
/// known timestamp, advance the ledger by a known duration, then assert the
/// returned amount, the emitted return value, and the on-chain token movement
/// all equal `elapsed * REWARD_RATE` exactly.
#[test]
fn test_claim_rewards_proportional_to_time_and_rate() {
    let (env, staking, user, collection, reward_token) = setup_for_claim();

    // Stake at t = 1000.
    env.ledger().set_timestamp(1000);
    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);

    // Advance 500 seconds: elapsed = 1500 - 1000 = 500.
    env.ledger().set_timestamp(1500);

    let elapsed: i128 = 500;
    let expected = elapsed * REWARD_RATE; // 500 * 1_000_000 = 500_000_000

    let paid = staking.claim_rewards(&user);
    assert_eq!(
        paid, expected,
        "claim must equal elapsed_seconds * reward_rate exactly"
    );
    // The tokens actually left the contract and reached the user.
    assert_eq!(
        reward_token.balance(&user),
        expected,
        "user's reward-token balance must match the exact computed payout"
    );

    // The clock reset on claim: an immediate re-claim has zero new accrual and
    // therefore reverts with NoRewardsToClaim rather than paying anything again.
    let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        staking.claim_rewards(&user);
    }));
    assert!(
        again.is_err(),
        "re-claiming with no elapsed time must revert (clock was reset)"
    );
}

/// Partial-period / multi-claim: claiming resets `staked_at`, so a second claim
/// after more time reflects ONLY the newly-elapsed window — no double-counting of
/// the already-claimed period — and the two claims sum to the full-duration reward.
#[test]
fn test_claim_rewards_multiple_sequential_claims_no_double_count() {
    let (env, staking, user, collection, reward_token) = setup_for_claim();

    // Stake at t = 1000.
    env.ledger().set_timestamp(1000);
    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);

    // First claim after 300s: elapsed = 300.
    env.ledger().set_timestamp(1300);
    let first_expected = 300i128 * REWARD_RATE;
    let first = staking.claim_rewards(&user);
    assert_eq!(
        first, first_expected,
        "first claim covers the first 300s only"
    );

    // Second claim after a further 700s: elapsed measured from the reset baseline
    // (1300), so only 700s counts — NOT 1000s from the original stake.
    env.ledger().set_timestamp(2000);
    let second_expected = 700i128 * REWARD_RATE;
    let second = staking.claim_rewards(&user);
    assert_eq!(
        second, second_expected,
        "second claim reflects only the newly-elapsed 700s, no double-count"
    );

    // The two claims summed equal the reward for the full 1000s window: no accrual
    // was lost or duplicated across the claim boundary.
    let total_expected = 1000i128 * REWARD_RATE;
    assert_eq!(
        first + second,
        total_expected,
        "sum of sequential claims must equal the full-duration reward"
    );
    assert_eq!(
        reward_token.balance(&user),
        total_expected,
        "user's total received tokens must equal the full-duration reward"
    );
}

/// Zero-duration edge case: claiming immediately after staking accrues nothing.
///
/// FINDING NOTE: the contract does NOT pay zero here — it takes the
/// `total_rewards <= 0` branch (contract.rs:356) and reverts with
/// `NoRewardsToClaim`. This is an intentional, named revert (no underflow: the
/// `now - staked_at` subtraction is 0, not negative), so we assert the panic
/// rather than a zero payout.
#[test]
fn test_claim_rewards_zero_duration_reverts() {
    let (env, staking, user, collection, reward_token) = setup_for_claim();

    env.ledger().set_timestamp(1000);
    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);

    // No time advance: elapsed = 0, rewards_earned = 0 -> total = 0 -> revert.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        staking.claim_rewards(&user);
    }));
    assert!(
        result.is_err(),
        "claiming with zero elapsed time must revert with NoRewardsToClaim"
    );
    assert_eq!(
        staking
            .get_staked_position(&user, &collection, &0)
            .unwrap()
            .staked_at,
        1000,
        "a zero-reward claim must not reset the position timestamp"
    );

    // Nothing was paid out.
    assert_eq!(
        reward_token.balance(&user),
        0,
        "no reward tokens should move on a zero-duration claim"
    );
}

// Issue #553 (literal ask): unstaking an NFT the caller never staked must fail
// with the typed `NotStaked` error — not a generic panic — and must not mutate
// any state as a side effect. The position lookup is keyed by the caller's own
// address (DataKey::StakedPosition(user, token, id)), so "never staked" is the
// canonical path through the `NotStaked` guard in `unstake_erc721`.
#[test]
fn test_unstake_fails_when_not_staked() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    // Mint the token to the user but deliberately never stake it.
    mint_token(&env, &collection, &user, 0);

    // Sanity: precondition state is empty before the failing call.
    assert!(
        staking
            .get_staked_position(&user, &collection, &0)
            .is_none(),
        "no position should exist before staking"
    );
    assert_eq!(staking.total_staked(), 0);

    // The call must revert with the typed `NotStaked` error, asserted exactly
    // via the generated `try_` client method (repo-wide convention).
    let err = staking
        .try_unstake(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());

    // No storage mutation must have occurred: no stray position, unchanged
    // total, and the NFT still owned by the user (never moved to the pool).
    assert!(
        staking
            .get_staked_position(&user, &collection, &0)
            .is_none(),
        "failed unstake must not create a staking record"
    );
    assert_eq!(
        staking.total_staked(),
        0,
        "failed unstake must not change total staked"
    );
    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user, "token ownership must be unchanged");
}

// Adjacent gap found during #553 work (not the issue's literal scope): unstaking
// an NFT that *is* staked, but by a *different* user, must also fail with
// `NotStaked` for the caller. Because positions are keyed by caller address, the
// victim's position lives under a different key and is invisible to the attacker
// — so this correctly collapses to the same `NotStaked` guard. This test proves
// a caller cannot unstake (and thereby steal) another user's staked NFT, and
// that the victim's position and the NFT custody are left intact.
#[test]
fn test_unstake_fails_when_staked_by_different_user() {
    let (env, staking, victim, collection, _admin) = setup_with_mock();
    let attacker = Address::generate(&env);

    // Victim legitimately stakes token 0.
    mint_token(&env, &collection, &victim, 0);
    staking.stake(&victim, &collection, &0);
    assert!(staking
        .get_staked_position(&victim, &collection, &0)
        .is_some());
    assert_eq!(staking.total_staked(), 1);

    // Attacker (who has staked nothing) tries to unstake the victim's token.
    let err = staking
        .try_unstake(&attacker, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());

    // The victim's position must be untouched and the pool must still custody
    // the NFT — the attacker must not have been able to divert it.
    assert!(
        staking
            .get_staked_position(&victim, &collection, &0)
            .is_some(),
        "victim's staking record must remain intact"
    );
    assert_eq!(
        staking.total_staked(),
        1,
        "failed unstake by non-staker must not change total staked"
    );
    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(
        owner, staking.address,
        "NFT must remain in the staking pool's custody"
    );
}

// ── Issue #829: is_paused ────────────────────────────────────────────────────

/// Default state: a freshly initialized pool is not paused.
#[test]
fn test_is_paused_defaults_to_false() {
    let (_env, staking, _user, _collection, _admin) = setup_with_mock();
    assert!(!staking.is_paused());
}

/// `is_paused` reflects `set_paused` toggles exactly.
#[test]
fn test_is_paused_reflects_set_paused() {
    let (_env, staking, _user, _collection, _admin) = setup_with_mock();

    staking.set_paused(&true);
    assert!(staking.is_paused());

    staking.set_paused(&false);
    assert!(!staking.is_paused());
}

/// When paused, stake entrypoint is gated by `ContractPaused`
/// but stakers can retrieve their NFTs via unstake.
#[test]
fn test_is_paused_blocks_stake_but_allows_unstake() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);

    staking.set_paused(&true);
    assert!(staking.is_paused());

    // New stakes are rejected while paused.
    mint_token(&env, &collection, &user, 1);
    let stake_err = staking
        .try_stake_erc721(&user, &collection, &1)
        .unwrap_err()
        .unwrap();
    assert_eq!(stake_err, StakingError::ContractPaused.into());

    // Unstaking the existing position succeeds while paused (user principal is not frozen).
    staking.unstake_erc721(&user, &collection, &0);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);

    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

// ── Issue #832: unstake_erc721 ───────────────────────────────────────────────

/// Happy path: direct `unstake_erc721` returns the NFT and clears all state.
#[test]
fn test_unstake_erc721_happy_path_returns_nft_and_clears_state() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);
    assert_eq!(staking.total_staked(), 1);

    staking.unstake_erc721(&user, &collection, &0);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(staking.get_user_stakes(&user).len(), 0);

    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

/// Rewards path: `unstake_erc721` pays `elapsed * rate` before wiping the position.
#[test]
fn test_unstake_erc721_pays_accrued_rewards() {
    let (env, staking, user, collection, reward_token) = setup_for_claim();

    env.ledger().set_timestamp(1000);
    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    env.ledger().set_timestamp(1500);
    staking.unstake_erc721(&user, &collection, &0);

    let expected = 500i128 * REWARD_RATE;
    assert_eq!(reward_token.balance(&user), expected);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);

    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

/// Direct `unstake_erc721` on a never-staked token reverts with `NotStaked`.
#[test]
fn test_unstake_erc721_fails_when_not_staked() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);

    let err = staking
        .try_unstake_erc721(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());
    assert_eq!(staking.total_staked(), 0);

    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

/// Paused pool: `unstake_erc721` succeeds even when paused.
#[test]
fn test_unstake_erc721_succeeds_when_paused() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    staking.set_paused(&true);
    staking.unstake_erc721(&user, &collection, &0);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 0u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

/// Wrong collection: `unstake_erc721` reverts with `InvalidToken`.
#[test]
fn test_unstake_erc721_fails_with_wrong_token() {
    let (env, staking, user, collection, _admin) = setup_with_mock();
    let wrong_token = Address::generate(&env);

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    let err = staking
        .try_unstake_erc721(&user, &wrong_token, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidToken.into());

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert_eq!(staking.total_staked(), 1);
}

/// Underfunded rewards: `unstake_erc721` reverts with `InsufficientRewardBalance`.
#[test]
fn test_unstake_erc721_fails_when_insufficient_reward_balance() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let collection = env.register_contract(None, mock_nft::MockNft);
    let reward_token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);
    staking.init(&admin, &collection, &reward_token, &REWARD_RATE);

    // Fund with a dust amount so the accrued payout cannot be covered.
    StellarAssetClient::new(&env, &reward_token).mint(&staking_id, &1_000_i128);

    env.ledger().set_timestamp(1000);
    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);

    env.ledger().set_timestamp(1500);
    let err = staking
        .try_unstake_erc721(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InsufficientRewardBalance.into());

    // Failed unstake must not wipe the position.
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert_eq!(staking.total_staked(), 1);
}

/// Second unstake of the same token reverts with `NotStaked`.
#[test]
fn test_unstake_erc721_double_unstake_fails() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake_erc721(&user, &collection, &0);
    staking.unstake_erc721(&user, &collection, &0);

    let err = staking
        .try_unstake_erc721(&user, &collection, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());
    assert_eq!(staking.total_staked(), 0);
}

// ── Shared helpers for issues #822–#825 (init / admin / nft address) ─────────

const MAX_REWARD_RATE: i128 = 1_000_000_000_000_000;

/// Registers a staking contract that has *not* been initialized yet.
fn setup_uninitialized() -> (Env, NftStakingClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    (env, staking)
}

/// True if `addr` authorized the most recent top-level invocation.
fn authorized(env: &Env, addr: &Address) -> bool {
    env.auths().iter().any(|(a, _)| a == addr)
}

/// Error surfaced to the caller when a required `require_auth` is missing.
fn auth_error() -> soroban_sdk::Error {
    soroban_sdk::Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
}

/// Mocks a single-address authorization for `fn_name(args)` on the pool.
fn mock_single_auth(
    env: &Env,
    staking: &NftStakingClient,
    signer: &Address,
    fn_name: &'static str,
    args: soroban_sdk::Vec<soroban_sdk::Val>,
) {
    env.mock_auths(&[MockAuth {
        address: signer,
        invoke: &MockAuthInvoke {
            contract: &staking.address,
            fn_name,
            args,
            sub_invokes: &[],
        },
    }]);
}

// ── Issue #822: init ─────────────────────────────────────────────────────────

/// Happy path: `init` persists admin, collection, reward token and rate, and
/// leaves the pool unpaused and empty.
#[test]
fn test_init_stores_full_config() {
    let (env, staking) = setup_uninitialized();
    let admin = Address::generate(&env);
    let nft = Address::generate(&env);
    let reward_token = Address::generate(&env);

    staking.init(&admin, &nft, &reward_token, &1_000_000i128);

    assert_eq!(staking.get_admin(), Some(admin));
    assert_eq!(staking.get_nft_address(), nft);
    assert_eq!(staking.get_reward_token(), reward_token);
    assert_eq!(staking.get_reward_rate(), 1_000_000i128);
    assert!(!staking.is_paused());
    assert_eq!(staking.total_staked(), 0);
}

/// `init` requires the admin's authorization.
#[test]
fn test_init_requires_admin_auth() {
    let (env, staking) = setup_uninitialized();
    let admin = Address::generate(&env);

    staking.init(
        &admin,
        &Address::generate(&env),
        &Address::generate(&env),
        &1i128,
    );
    assert!(authorized(&env, &admin));
}

/// Without the admin's signature `init` fails and nothing is stored.
#[test]
fn test_init_fails_without_admin_auth() {
    let env = Env::default();
    let staking_id = env.register(crate::NftStaking, ());
    let staking = NftStakingClient::new(&env, &staking_id);

    let err = staking
        .try_init(
            &Address::generate(&env),
            &Address::generate(&env),
            &Address::generate(&env),
            &1i128,
        )
        .unwrap_err()
        .unwrap();
    assert_eq!(err, auth_error());
    assert_eq!(staking.get_admin(), None);
}

/// A second `init` reverts with `AlreadyInitialized` and cannot overwrite the
/// original configuration, even when called by a different admin.
#[test]
fn test_init_twice_fails_and_preserves_config() {
    let (env, staking, admin, _user1, _user2) = setup();
    let original_nft = staking.get_nft_address();
    let original_reward = staking.get_reward_token();

    let attacker = Address::generate(&env);
    let err = staking
        .try_init(
            &attacker,
            &Address::generate(&env),
            &Address::generate(&env),
            &5i128,
        )
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::AlreadyInitialized.into());

    assert_eq!(staking.get_admin(), Some(admin));
    assert_eq!(staking.get_nft_address(), original_nft);
    assert_eq!(staking.get_reward_token(), original_reward);
    assert_eq!(staking.get_reward_rate(), 1_000_000i128);
}

/// Zero and negative reward rates are rejected with `InvalidRewardRate`.
#[test]
fn test_init_rejects_non_positive_reward_rate() {
    let (env, staking) = setup_uninitialized();
    let admin = Address::generate(&env);
    let nft = Address::generate(&env);
    let reward_token = Address::generate(&env);

    for rate in [0i128, -1i128, i128::MIN] {
        let err = staking
            .try_init(&admin, &nft, &reward_token, &rate)
            .unwrap_err()
            .unwrap();
        assert_eq!(err, StakingError::InvalidRewardRate.into());
    }
    assert_eq!(staking.get_admin(), None);
}

/// Rates above the cap are rejected with `RewardRateTooHigh`.
#[test]
fn test_init_rejects_reward_rate_above_max() {
    let (env, staking) = setup_uninitialized();
    let admin = Address::generate(&env);
    let nft = Address::generate(&env);
    let reward_token = Address::generate(&env);

    for rate in [MAX_REWARD_RATE + 1, i128::MAX] {
        let err = staking
            .try_init(&admin, &nft, &reward_token, &rate)
            .unwrap_err()
            .unwrap();
        assert_eq!(err, StakingError::RewardRateTooHigh.into());
    }
    assert_eq!(staking.get_admin(), None);
}

/// Boundary values: a rate of exactly 1 and exactly the cap are both accepted.
#[test]
fn test_init_accepts_boundary_reward_rates() {
    for rate in [1i128, MAX_REWARD_RATE] {
        let (env, staking) = setup_uninitialized();
        staking.init(
            &Address::generate(&env),
            &Address::generate(&env),
            &Address::generate(&env),
            &rate,
        );
        assert_eq!(staking.get_reward_rate(), rate);
    }
}

/// A rejected `init` does not burn the one-shot initializer: a subsequent
/// valid call still succeeds.
#[test]
fn test_init_succeeds_after_failed_attempt() {
    let (env, staking) = setup_uninitialized();
    let admin = Address::generate(&env);
    let nft = Address::generate(&env);
    let reward_token = Address::generate(&env);

    assert!(staking
        .try_init(&admin, &nft, &reward_token, &0i128)
        .is_err());

    staking.init(&admin, &nft, &reward_token, &42i128);
    assert_eq!(staking.get_admin(), Some(admin));
    assert_eq!(staking.get_nft_address(), nft);
    assert_eq!(staking.get_reward_rate(), 42i128);
}

// ── Issue #823: set_admin ────────────────────────────────────────────────────

/// Happy path: the admin is replaced and both the current and the incoming
/// admin must authorize the rotation.
#[test]
fn test_set_admin_updates_admin_with_both_auths() {
    let (env, staking, admin, new_admin, _user2) = setup();

    staking.set_admin(&new_admin);

    assert!(authorized(&env, &admin));
    assert!(authorized(&env, &new_admin));
    assert_eq!(staking.get_admin(), Some(new_admin));
}

/// Re-setting the current admin is a harmless no-op.
#[test]
fn test_set_admin_to_same_address() {
    let (_env, staking, admin, _user1, _user2) = setup();

    staking.set_admin(&admin);
    assert_eq!(staking.get_admin(), Some(admin));
}

/// Before `init` there is no admin, so `set_admin` reverts with `Unauthorized`
/// rather than letting the first caller claim the pool.
#[test]
fn test_set_admin_fails_before_init() {
    let (env, staking) = setup_uninitialized();

    let err = staking
        .try_set_admin(&Address::generate(&env))
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::Unauthorized.into());
    assert_eq!(staking.get_admin(), None);
}

/// Only the current admin signing is not enough: the new admin must consent.
#[test]
fn test_set_admin_fails_without_new_admin_auth() {
    let (env, staking, admin, new_admin, _user2) = setup();

    mock_single_auth(
        &env,
        &staking,
        &admin,
        "set_admin",
        (&new_admin,).into_val(&env),
    );
    let err = staking.try_set_admin(&new_admin).unwrap_err().unwrap();
    assert_eq!(err, auth_error());
    assert_eq!(staking.get_admin(), Some(admin));
}

/// A non-admin cannot take over the pool by nominating themselves.
#[test]
fn test_set_admin_fails_when_called_by_non_admin() {
    let (env, staking, admin, attacker, _user2) = setup();

    mock_single_auth(
        &env,
        &staking,
        &attacker,
        "set_admin",
        (&attacker,).into_val(&env),
    );
    let err = staking.try_set_admin(&attacker).unwrap_err().unwrap();
    assert_eq!(err, auth_error());
    assert_eq!(staking.get_admin(), Some(admin));
}

/// After rotation the new admin holds admin rights and the old one loses them.
#[test]
fn test_set_admin_transfers_admin_privileges() {
    let (env, staking, old_admin, new_admin, _user2) = setup();

    staking.set_admin(&new_admin);

    mock_single_auth(
        &env,
        &staking,
        &old_admin,
        "set_paused",
        (true,).into_val(&env),
    );
    let err = staking.try_set_paused(&true).unwrap_err().unwrap();
    assert_eq!(err, auth_error());
    assert!(!staking.is_paused());

    mock_single_auth(
        &env,
        &staking,
        &new_admin,
        "set_paused",
        (true,).into_val(&env),
    );
    staking.set_paused(&true);
    assert!(staking.is_paused());
}

/// `set_admin` only touches the admin slot; pool config is left intact.
#[test]
fn test_set_admin_does_not_alter_pool_config() {
    let (_env, staking, _admin, new_admin, _user2) = setup();
    let nft = staking.get_nft_address();
    let reward_token = staking.get_reward_token();

    staking.set_admin(&new_admin);

    assert_eq!(staking.get_nft_address(), nft);
    assert_eq!(staking.get_reward_token(), reward_token);
    assert_eq!(staking.get_reward_rate(), 1_000_000i128);
}

// ── Issue #824: get_admin ────────────────────────────────────────────────────

/// Before `init` no admin is set.
#[test]
fn test_get_admin_none_before_init() {
    let (_env, staking) = setup_uninitialized();
    assert_eq!(staking.get_admin(), None);
}

/// After `init` the configured admin is returned.
#[test]
fn test_get_admin_returns_init_admin() {
    let (_env, staking, admin, _user1, _user2) = setup();
    assert_eq!(staking.get_admin(), Some(admin));
}

/// `get_admin` tracks every rotation made through `set_admin`.
#[test]
fn test_get_admin_reflects_successive_rotations() {
    let (env, staking, _admin, second, _user2) = setup();
    let third = Address::generate(&env);

    staking.set_admin(&second);
    assert_eq!(staking.get_admin(), Some(second));

    staking.set_admin(&third);
    assert_eq!(staking.get_admin(), Some(third));
}

/// `get_admin` is a public read: it needs no authorization.
#[test]
fn test_get_admin_requires_no_auth() {
    let (env, staking, admin, _user1, _user2) = setup();

    env.set_auths(&[]);
    assert_eq!(staking.get_admin(), Some(admin));
    assert!(env.auths().is_empty());
}

/// A failed `set_admin` leaves `get_admin` unchanged.
#[test]
fn test_get_admin_unchanged_after_failed_set_admin() {
    let (env, staking, admin, attacker, _user2) = setup();

    env.set_auths(&[]);
    assert!(staking.try_set_admin(&attacker).is_err());
    assert_eq!(staking.get_admin(), Some(admin));
}

// ── Issue #825: get_nft_address ──────────────────────────────────────────────

/// Happy path: returns the collection passed to `init`.
#[test]
fn test_get_nft_address_returns_init_collection() {
    let (_env, staking, _user, collection, _admin) = setup_with_mock();
    assert_eq!(staking.get_nft_address(), collection);
}

/// Before `init` the getter reverts with `NotInitialized`.
#[test]
fn test_get_nft_address_fails_before_init() {
    let (_env, staking) = setup_uninitialized();

    let err = staking.try_get_nft_address().unwrap_err().unwrap();
    assert_eq!(err, StakingError::NotInitialized.into());
}

/// A rejected `init` must not leave a partially stored collection behind.
#[test]
fn test_get_nft_address_fails_after_rejected_init() {
    let (env, staking) = setup_uninitialized();

    assert!(staking
        .try_init(
            &Address::generate(&env),
            &Address::generate(&env),
            &Address::generate(&env),
            &(MAX_REWARD_RATE + 1),
        )
        .is_err());

    let err = staking.try_get_nft_address().unwrap_err().unwrap();
    assert_eq!(err, StakingError::NotInitialized.into());
}

/// The collection is immutable: re-init, admin rotation and pausing do not
/// change it.
#[test]
fn test_get_nft_address_immutable_after_init() {
    let (env, staking, _user, collection, _admin) = setup_with_mock();

    assert!(staking
        .try_init(
            &Address::generate(&env),
            &Address::generate(&env),
            &Address::generate(&env),
            &1i128,
        )
        .is_err());
    staking.set_admin(&Address::generate(&env));
    staking.set_paused(&true);

    assert_eq!(staking.get_nft_address(), collection);
}

/// `get_nft_address` is a public read: it needs no authorization.
#[test]
fn test_get_nft_address_requires_no_auth() {
    let (env, staking, _user, collection, _admin) = setup_with_mock();

    env.set_auths(&[]);
    assert_eq!(staking.get_nft_address(), collection);
    assert!(env.auths().is_empty());
}

/// Each pool reports its own collection; pools do not share this slot.
#[test]
fn test_get_nft_address_is_per_pool() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let reward_token = Address::generate(&env);
    let nft_a = Address::generate(&env);
    let nft_b = Address::generate(&env);

    let pool_a = NftStakingClient::new(&env, &env.register(crate::NftStaking, ()));
    let pool_b = NftStakingClient::new(&env, &env.register(crate::NftStaking, ()));
    pool_a.init(&admin, &nft_a, &reward_token, &1i128);
    pool_b.init(&admin, &nft_b, &reward_token, &1i128);

    assert_eq!(pool_a.get_nft_address(), nft_a);
    assert_eq!(pool_b.get_nft_address(), nft_b);
}

/// The stored collection is what gates staking: other collections are rejected.
#[test]
fn test_get_nft_address_gates_stake() {
    let (env, staking, user, collection, _admin) = setup_with_mock();
    let other = env.register(mock_nft::MockNft, ());
    mint_token(&env, &other, &user, 0);

    assert_ne!(staking.get_nft_address(), other);
    let err = staking.try_stake(&user, &other, &0).unwrap_err().unwrap();
    assert_eq!(err, StakingError::InvalidToken.into());
    assert_eq!(staking.get_nft_address(), collection);
}

// ── Mock ERC-1155 for issues #831 / #833 ─────────────────────────────────────

mod mock_erc1155 {
    use soroban_sdk::{contract, contractimpl, contracttype, Address, Bytes, Env};

    #[contracttype]
    pub enum DataKey {
        Balance(Address, u64),
    }

    #[contract]
    pub struct MockErc1155;

    #[contractimpl]
    impl MockErc1155 {
        pub fn mint(env: Env, to: Address, token_id: u64, amount: i128) {
            let bal: i128 = env
                .storage()
                .persistent()
                .get(&DataKey::Balance(to.clone(), token_id))
                .unwrap_or(0);
            env.storage()
                .persistent()
                .set(&DataKey::Balance(to.clone(), token_id), &(bal + amount));
        }

        pub fn balance_of(env: Env, owner: Address, token_id: u64) -> i128 {
            env.storage()
                .persistent()
                .get(&DataKey::Balance(owner, token_id))
                .unwrap_or(0)
        }

        /// Mirrors the ERC-1155 entrypoint the staking pool invokes:
        /// `safe_transfer_from(from, to, token_id, amount: i128, data)`.
        pub fn safe_transfer_from(
            env: Env,
            from: Address,
            to: Address,
            token_id: u64,
            amount: i128,
            _data: Bytes,
        ) {
            let from_bal: i128 = env
                .storage()
                .persistent()
                .get(&DataKey::Balance(from.clone(), token_id))
                .unwrap_or(0);
            if from_bal < amount {
                panic!("insufficient balance");
            }
            env.storage().persistent().set(
                &DataKey::Balance(from.clone(), token_id),
                &(from_bal - amount),
            );
            let to_bal: i128 = env
                .storage()
                .persistent()
                .get(&DataKey::Balance(to.clone(), token_id))
                .unwrap_or(0);
            env.storage()
                .persistent()
                .set(&DataKey::Balance(to.clone(), token_id), &(to_bal + amount));
        }
    }
}

/// Pool wired against a MockErc1155 collection. Returns
/// `(env, staking, user, collection, admin)` like `setup_with_mock`.
fn setup_erc1155() -> (Env, NftStakingClient<'static>, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let collection = env.register_contract(None, mock_erc1155::MockErc1155);
    // Rewards are paid out on unstake, so the pool needs a real, funded
    // reward token.
    let reward_token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    staking.init(&admin, &collection, &reward_token, &1_000_000i128);
    StellarAssetClient::new(&env, &reward_token).mint(&staking_id, &1_000_000_000_000_i128);

    (env, staking, user, collection, admin)
}

fn mint_erc1155(env: &Env, collection: &Address, to: &Address, token_id: u64, amount: i128) {
    env.invoke_contract::<()>(
        collection,
        &Symbol::new(env, "mint"),
        soroban_sdk::vec![
            env,
            to.clone().into_val(env),
            token_id.into_val(env),
            amount.into_val(env),
        ],
    );
}

fn erc1155_balance(env: &Env, collection: &Address, owner: &Address, token_id: u64) -> i128 {
    env.invoke_contract(
        collection,
        &Symbol::new(env, "balance_of"),
        soroban_sdk::vec![env, owner.clone().into_val(env), token_id.into_val(env)],
    )
}

// ── Issue #831: stake_erc1155 ───────────────────────────────────────────────

/// Happy path: `stake_erc1155` creates a position, escrows the tokens in the
/// pool, and records the stake against the user.
#[test]
fn test_stake_erc1155_happy_path_creates_position_and_escrows_tokens() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);

    let pos = staking.get_staked_position(&user, &collection, &0).unwrap();
    assert_eq!(pos.owner, user);
    assert_eq!(pos.token_address, collection);
    assert_eq!(pos.token_id, 0);
    assert_eq!(pos.staked_at, env.ledger().timestamp());
    assert_eq!(pos.rewards_earned, 0);

    assert_eq!(staking.total_staked(), 4);
    assert_eq!(staking.get_user_stakes(&user).len(), 1);

    // Tokens moved from the user into the pool's custody.
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 6);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 4);
}

/// Paused pool: `stake_erc1155` reverts with `ContractPaused` and moves nothing.
#[test]
fn test_stake_erc1155_fails_when_paused() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.set_paused(&true);

    let err = staking
        .try_stake_erc1155(&user, &collection, &0, &1)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::ContractPaused.into());

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
}

/// Wrong collection: `stake_erc1155` reverts with `InvalidToken`.
#[test]
fn test_stake_erc1155_fails_with_wrong_token() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    let wrong_token = Address::generate(&env);

    mint_erc1155(&env, &collection, &user, 0, 10);

    let err = staking
        .try_stake_erc1155(&user, &wrong_token, &0, &1)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidToken.into());

    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
}

/// Second stake of the same token id reverts with `AlreadyStaked` and the
/// first position's escrow is untouched.
#[test]
fn test_stake_erc1155_double_stake_fails() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);

    let err = staking
        .try_stake_erc1155(&user, &collection, &0, &1)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::AlreadyStaked.into());

    assert_eq!(staking.total_staked(), 4);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 6);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 4);
}

/// Staking more units than the user owns fails in the token transfer, and no
/// position or escrow is created as a side effect.
#[test]
fn test_stake_erc1155_fails_when_insufficient_balance() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 2);

    // The mock's `safe_transfer_from` panics when from-balance < amount.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        staking.stake_erc1155(&user, &collection, &0, &5);
    }));
    assert!(result.is_err(), "staking more than owned must fail");

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 2);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 0);
}

/// Distinct token ids are distinct positions in the same pool.
#[test]
fn test_stake_erc1155_multiple_token_ids() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 5);
    mint_erc1155(&env, &collection, &user, 1, 5);
    staking.stake_erc1155(&user, &collection, &0, &2);
    staking.stake_erc1155(&user, &collection, &1, &3);

    assert_eq!(staking.total_staked(), 5);
    assert_eq!(staking.get_user_stakes(&user).len(), 2);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert!(staking
        .get_staked_position(&user, &collection, &1)
        .is_some());
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 2);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 1), 3);
}

// ── Issue #833: unstake_erc1155 ─────────────────────────────────────────────

/// Happy path: `unstake_erc1155` returns the escrowed tokens and clears all
/// staking state.
#[test]
fn test_unstake_erc1155_happy_path_returns_tokens_and_clears_state() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);
    assert_eq!(staking.total_staked(), 4);

    staking.unstake_erc1155(&user, &collection, &0, &4);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(staking.get_user_stakes(&user).len(), 0);

    // Tokens returned to the user; pool holds none.
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 0);
}

/// Never-staked token: `unstake_erc1155` reverts with `NotStaked` and does
/// not move any tokens.
#[test]
fn test_unstake_erc1155_fails_when_not_staked() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);

    let err = staking
        .try_unstake_erc1155(&user, &collection, &0, &1)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());

    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 0);
}

/// Paused pool: `unstake_erc1155` succeeds even when paused and returns escrowed tokens.
#[test]
fn test_unstake_erc1155_succeeds_when_paused() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);
    staking.set_paused(&true);

    staking.unstake_erc1155(&user, &collection, &0, &4);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
}

/// Wrong collection: `unstake_erc1155` reverts with `InvalidToken`.
#[test]
fn test_unstake_erc1155_fails_with_wrong_token() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    let wrong_token = Address::generate(&env);

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);

    let err = staking
        .try_unstake_erc1155(&user, &wrong_token, &0, &4)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidToken.into());

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert_eq!(staking.total_staked(), 4);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 4);
}

/// Second unstake of the same token id reverts with `NotStaked`.
#[test]
fn test_unstake_erc1155_double_unstake_fails() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);
    staking.unstake_erc1155(&user, &collection, &0, &4);

    let err = staking
        .try_unstake_erc1155(&user, &collection, &0, &4)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
}

/// Positions are keyed by the caller, so a non-staker cannot unstake (and
/// thereby steal) another user's escrowed tokens.
#[test]
fn test_unstake_erc1155_fails_for_different_user() {
    let (env, staking, victim, collection, _admin) = setup_erc1155();
    let attacker = Address::generate(&env);

    mint_erc1155(&env, &collection, &victim, 0, 10);
    staking.stake_erc1155(&victim, &collection, &0, &4);

    let err = staking
        .try_unstake_erc1155(&attacker, &collection, &0, &4)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::NotStaked.into());

    // Victim's position and the pool's escrow are intact.
    assert!(staking
        .get_staked_position(&victim, &collection, &0)
        .is_some());
    assert_eq!(staking.total_staked(), 4);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 4);
    assert_eq!(erc1155_balance(&env, &collection, &victim, 0), 6);
    assert_eq!(erc1155_balance(&env, &collection, &attacker, 0), 0);
}

/// Accrual path: unstaking after time has elapsed still succeeds, returns
/// the escrowed tokens, and transfers the exact reward tokens to user.
#[test]
fn test_unstake_erc1155_after_time_passes_still_returns_tokens() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    env.ledger().set_timestamp(1000);
    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);

    let reward_token = staking.get_reward_token();
    let reward_client = TokenClient::new(&env, &reward_token);
    assert_eq!(reward_client.balance(&user), 0);
    let contract_bal_before = reward_client.balance(&staking.address);

    env.ledger().set_timestamp(2500);
    staking.unstake_erc1155(&user, &collection, &0, &4);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 0);

    let expected_rewards = 4 * 1_500 * 1_000_000i128;
    assert_eq!(reward_client.balance(&user), expected_rewards);
    assert_eq!(
        reward_client.balance(&staking.address),
        contract_bal_before - expected_rewards
    );
}

#[test]
fn test_unstake_erc1155_transfers_reward_tokens_and_updates_contract_balance() {
    let (env, staking, user, collection, _admin) = setup_erc1155();

    env.ledger().set_timestamp(1_000);
    mint_erc1155(&env, &collection, &user, 1, 5);
    staking.stake_erc1155(&user, &collection, &1, &5);

    let reward_token = staking.get_reward_token();
    let reward_client = TokenClient::new(&env, &reward_token);
    let initial_contract_balance = reward_client.balance(&staking.address);
    assert_eq!(reward_client.balance(&user), 0);

    env.ledger().set_timestamp(3_000); // 2_000 seconds
    staking.unstake_erc1155(&user, &collection, &1, &5);

    let expected_rewards = 5 * 2_000 * 1_000_000i128;
    assert_eq!(reward_client.balance(&user), expected_rewards);
    assert_eq!(
        reward_client.balance(&staking.address),
        initial_contract_balance - expected_rewards
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #11)")]
fn test_unstake_erc1155_fails_when_insufficient_reward_balance() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let collection = env.register_contract(None, mock_erc1155::MockErc1155);
    let reward_token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);

    // Initialized with rate, but NOT funded with any reward tokens
    staking.init(&admin, &collection, &reward_token, &1_000_000i128);

    env.ledger().set_timestamp(1_000);
    mint_erc1155(&env, &collection, &user, 0, 5);
    staking.stake_erc1155(&user, &collection, &0, &5);

    env.ledger().set_timestamp(2_000);
    // Unstaking attempts to transfer rewards, but contract balance is 0 => InsufficientRewardBalance (#11)
    staking.unstake_erc1155(&user, &collection, &0, &5);
}

// ── Issue #1092: concurrent ERC-1155 stakes across distinct users ───────────

/// Two users stake different quantities of the same ERC-1155 token id into
/// the same pool at different timestamps, then unstake at different times.
/// Positions, escrowed quantities and reward accrual must stay isolated per
/// user, and `total_staked` must track every stake and unstake.
#[test]
fn test_stake_erc1155_concurrent_users_same_token_id_are_isolated() {
    let (env, staking, user_a, collection, _admin) = setup_erc1155();
    let user_b = Address::generate(&env);
    let pool = staking.address.clone();
    let rate = staking.get_reward_rate();
    let token_id = 0u64;

    mint_erc1155(&env, &collection, &user_a, token_id, 10);
    mint_erc1155(&env, &collection, &user_b, token_id, 20);

    env.ledger().set_timestamp(1_000);
    staking.stake_erc1155(&user_a, &collection, &token_id, &4);
    assert_eq!(staking.total_staked(), 4);

    env.ledger().set_timestamp(1_500);
    staking.stake_erc1155(&user_b, &collection, &token_id, &7);
    assert_eq!(staking.total_staked(), 11);

    // Each user owns a distinct position keyed by (user, collection, token_id).
    let position_a = staking
        .get_staked_position(&user_a, &collection, &token_id)
        .unwrap();
    let position_b = staking
        .get_staked_position(&user_b, &collection, &token_id)
        .unwrap();
    assert_eq!(
        (position_a.owner.clone(), position_a.staked_at),
        (user_a.clone(), 1_000)
    );
    assert_eq!(
        (position_b.owner.clone(), position_b.staked_at),
        (user_b.clone(), 1_500)
    );
    assert_eq!(staking.get_user_stakes(&user_a).get(0), Some(position_a));
    assert_eq!(staking.get_user_stakes(&user_a).len(), 1);
    assert_eq!(
        staking.get_user_stakes(&user_b).get(0),
        Some(position_b.clone())
    );
    assert_eq!(staking.get_user_stakes(&user_b).len(), 1);

    assert_eq!(erc1155_balance(&env, &collection, &user_a, token_id), 6);
    assert_eq!(erc1155_balance(&env, &collection, &user_b, token_id), 13);
    assert_eq!(erc1155_balance(&env, &collection, &pool, token_id), 11);

    // Rewards accrue from each user's own stake time.
    env.ledger().set_timestamp(2_000);
    assert_eq!(staking.calculate_rewards(&user_a), 1_000 * rate * 4);
    assert_eq!(staking.calculate_rewards(&user_b), 500 * rate * 7);

    // User A unstakes first; User B's position and accrual are untouched.
    staking.unstake_erc1155(&user_a, &collection, &token_id, &4);
    assert_eq!(staking.total_staked(), 7);
    assert!(staking
        .get_staked_position(&user_a, &collection, &token_id)
        .is_none());
    assert_eq!(staking.get_user_stakes(&user_a).len(), 0);
    assert_eq!(
        staking.get_staked_position(&user_b, &collection, &token_id),
        Some(position_b)
    );
    assert_eq!(staking.calculate_rewards(&user_a), 0);
    assert_eq!(staking.calculate_rewards(&user_b), 500 * rate * 7);

    assert_eq!(erc1155_balance(&env, &collection, &user_a, token_id), 10);
    assert_eq!(erc1155_balance(&env, &collection, &user_b, token_id), 13);
    assert_eq!(erc1155_balance(&env, &collection, &pool, token_id), 7);

    // User B unstakes at a later interval.
    env.ledger().set_timestamp(3_200);
    assert_eq!(staking.calculate_rewards(&user_b), 1_700 * rate * 7);
    staking.unstake_erc1155(&user_b, &collection, &token_id, &7);
    assert_eq!(staking.total_staked(), 0);
    assert!(staking
        .get_staked_position(&user_b, &collection, &token_id)
        .is_none());
    assert_eq!(staking.get_user_stakes(&user_b).len(), 0);

    assert_eq!(erc1155_balance(&env, &collection, &user_b, token_id), 20);
    assert_eq!(erc1155_balance(&env, &collection, &pool, token_id), 0);
}

// Regression for issue #1210: ERC-1155 rewards scale with the escrowed quantity,
// and claiming resets accrual without double-paying a previous interval.
#[test]
fn test_erc1155_rewards_scale_with_amount_and_reset_after_claim() {
    let (env, staking, single, collection, _admin) = setup_erc1155();
    let multiple = Address::generate(&env);
    let rate = staking.get_reward_rate();

    mint_erc1155(&env, &collection, &single, 0, 1);
    mint_erc1155(&env, &collection, &multiple, 0, 10);

    env.ledger().set_timestamp(1_000);
    staking.stake_erc1155(&single, &collection, &0, &1);
    staking.stake_erc1155(&multiple, &collection, &0, &10);

    env.ledger().set_timestamp(1_010);
    assert_eq!(staking.calculate_rewards(&single), 10 * rate);
    assert_eq!(staking.calculate_rewards(&multiple), 100 * rate);

    assert_eq!(staking.claim_rewards(&single), 10 * rate);
    assert_eq!(staking.claim_rewards(&multiple), 100 * rate);
    assert_eq!(staking.calculate_rewards(&single), 0);
    assert_eq!(staking.calculate_rewards(&multiple), 0);

    env.ledger().set_timestamp(1_020);
    assert_eq!(staking.claim_rewards(&single), 10 * rate);
    assert_eq!(staking.claim_rewards(&multiple), 100 * rate);
}

// ── Issue #834: get_staked_position ─────────────────────────────────────────

/// Never-staked token: the getter returns `None`.
#[test]
fn test_get_staked_position_returns_none_when_never_staked() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
}

/// After staking, every field of the position is populated correctly and
/// `staked_at` mirrors the ledger timestamp at stake time.
#[test]
fn test_get_staked_position_returns_full_position_after_stake() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    env.ledger().set_timestamp(1234);
    mint_token(&env, &collection, &user, 7);
    staking.stake(&user, &collection, &7);

    let pos = staking.get_staked_position(&user, &collection, &7).unwrap();
    assert_eq!(pos.owner, user);
    assert_eq!(pos.token_address, collection);
    assert_eq!(pos.token_id, 7);
    assert_eq!(pos.staked_at, 1234);
    assert_eq!(pos.rewards_earned, 0);
}

/// The lookup key includes the user address: another user's query for the
/// same token returns `None`.
#[test]
fn test_get_staked_position_is_scoped_to_caller() {
    let (env, staking, user1, collection, _admin) = setup_with_mock();
    let user2 = Address::generate(&env);

    mint_token(&env, &collection, &user1, 0);
    staking.stake(&user1, &collection, &0);

    assert!(staking
        .get_staked_position(&user1, &collection, &0)
        .is_some());
    assert!(staking
        .get_staked_position(&user2, &collection, &0)
        .is_none());
}

/// The lookup key includes the token id: a non-staked id returns `None` even
/// when the same user staked a different id from the same collection.
#[test]
fn test_get_staked_position_is_scoped_to_token_id() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert!(staking
        .get_staked_position(&user, &collection, &1)
        .is_none());
}

/// After unstaking, the position record is gone and the getter returns `None`.
#[test]
fn test_get_staked_position_returns_none_after_unstake() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    mint_token(&env, &collection, &user, 0);
    staking.stake(&user, &collection, &0);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());

    staking.unstake(&user, &collection, &0);
    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
}

/// Issue #1093: Unit tests for nft-staking paused contract rejection on all state-mutating functions (staking and claiming)
#[test]
fn test_paused_contract_rejection_on_all_state_mutating_functions_issue_1093() {
    let (env, staking, user, collection, _admin) = setup_with_mock();

    // A previously staked NFT must remain withdrawable during an emergency pause.
    mint_token(&env, &collection, &user, 99);
    staking.stake_erc721(&user, &collection, &99);

    staking.set_paused(&true);
    assert!(staking.is_paused());

    // No new deposits or reward claims while paused.
    mint_token(&env, &collection, &user, 100);
    let stake_err = staking
        .try_stake_erc721(&user, &collection, &100)
        .unwrap_err()
        .unwrap();
    assert_eq!(stake_err, StakingError::ContractPaused.into());

    let claim_err = staking.try_claim_rewards(&user).unwrap_err().unwrap();
    assert_eq!(claim_err, StakingError::ContractPaused.into());

    // Emergency withdrawal remains possible, even though the pool is paused.
    staking.unstake_erc721(&user, &collection, &99);
    assert_eq!(staking.total_staked(), 0);
    assert!(staking
        .get_staked_position(&user, &collection, &99)
        .is_none());
    assert!(staking
        .get_staked_position(&user, &collection, &100)
        .is_none());
    let owner: Address = env.invoke_contract(
        &collection,
        &Symbol::new(&env, "owner_of"),
        soroban_sdk::vec![&env, 99u64.into_val(&env)],
    );
    assert_eq!(owner, user);
}

// ── Issue #1209: ERC-1155 StakedPosition amount tracking & drain prevention ──

#[test]
fn test_unstake_erc1155_cannot_drain_more_than_staked_amount() {
    let (env, staking, attacker, collection, _admin) = setup_erc1155();
    let victim = Address::generate(&env);
    let token_id = 7_u64;

    // Victim stakes 100 tokens, attacker stakes 1 token
    mint_erc1155(&env, &collection, &victim, token_id, 100);
    mint_erc1155(&env, &collection, &attacker, token_id, 1);

    staking.stake_erc1155(&victim, &collection, &token_id, &100);
    staking.stake_erc1155(&attacker, &collection, &token_id, &1);

    // Attacker attempts to unstake 50 tokens (exceeding their staked amount of 1)
    let err = staking
        .try_unstake_erc1155(&attacker, &collection, &token_id, &50)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidAmount.into());

    // Pool balance and victim position remain intact
    assert_eq!(
        erc1155_balance(&env, &collection, &staking.address, token_id),
        101
    );
    assert_eq!(erc1155_balance(&env, &collection, &attacker, token_id), 0);
    assert_eq!(
        staking
            .get_staked_position(&attacker, &collection, &token_id)
            .unwrap()
            .amount,
        1
    );
}

#[test]
fn test_unstake_erc1155_partial_then_full_unstake() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    let token_id = 3_u64;

    mint_erc1155(&env, &collection, &user, token_id, 10);
    staking.stake_erc1155(&user, &collection, &token_id, &10);
    assert_eq!(
        staking
            .get_staked_position(&user, &collection, &token_id)
            .unwrap()
            .amount,
        10
    );
    assert_eq!(staking.total_staked(), 10);

    // Partial unstake of 4 tokens
    staking.unstake_erc1155(&user, &collection, &token_id, &4);
    let pos = staking
        .get_staked_position(&user, &collection, &token_id)
        .unwrap();
    assert_eq!(pos.amount, 6);
    assert_eq!(staking.total_staked(), 6);
    assert_eq!(erc1155_balance(&env, &collection, &user, token_id), 4);
    assert_eq!(
        erc1155_balance(&env, &collection, &staking.address, token_id),
        6
    );

    // Cannot unstake more than remaining 6
    let err = staking
        .try_unstake_erc1155(&user, &collection, &token_id, &7)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidAmount.into());

    // Full unstake of remaining 6 removes the position
    staking.unstake_erc1155(&user, &collection, &token_id, &6);
    assert!(staking
        .get_staked_position(&user, &collection, &token_id)
        .is_none());
    assert_eq!(staking.total_staked(), 0);
    assert_eq!(erc1155_balance(&env, &collection, &user, token_id), 10);
    assert_eq!(
        erc1155_balance(&env, &collection, &staking.address, token_id),
        0
    );
}

#[test]
fn test_stake_and_unstake_erc1155_zero_amount_rejected() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    let token_id = 5_u64;

    mint_erc1155(&env, &collection, &user, token_id, 5);

    let stake_err = staking
        .try_stake_erc1155(&user, &collection, &token_id, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(stake_err, StakingError::InvalidAmount.into());

    staking.stake_erc1155(&user, &collection, &token_id, &5);
    let unstake_err = staking
        .try_unstake_erc1155(&user, &collection, &token_id, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(unstake_err, StakingError::InvalidAmount.into());
}

// ── Issue #1212: reject zero amounts ────────────────────────────────────────
// `amount` is a `u64`, so negative amounts are unrepresentable; zero is the
// only invalid value.

#[test]
fn test_stake_erc1155_rejects_zero_amount() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    mint_erc1155(&env, &collection, &user, 0, 10);

    let err = staking
        .try_stake_erc1155(&user, &collection, &0, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidAmount.into());

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_none());
    assert_eq!(erc1155_balance(&env, &collection, &user, 0), 10);
}

#[test]
fn test_unstake_erc1155_rejects_zero_amount() {
    let (env, staking, user, collection, _admin) = setup_erc1155();
    mint_erc1155(&env, &collection, &user, 0, 10);
    staking.stake_erc1155(&user, &collection, &0, &4);

    let err = staking
        .try_unstake_erc1155(&user, &collection, &0, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, StakingError::InvalidAmount.into());

    assert!(staking
        .get_staked_position(&user, &collection, &0)
        .is_some());
    assert_eq!(erc1155_balance(&env, &collection, &staking.address, 0), 4);
}

#[test]
fn test_update_reward_rate_checkpoints_accrued_rewards() {
    let (env, staking, user, collection, _admin) = setup_with_mock();
    mint_token(&env, &collection, &user, 1);

    env.ledger().with_mut(|li| {
        li.timestamp = 1_000;
    });
    staking.stake_erc721(&user, &collection, &1);

    // 10 seconds at REWARD_RATE (1_000_000) = 10_000_000
    env.ledger().with_mut(|li| {
        li.timestamp = 1_010;
    });
    assert_eq!(staking.calculate_rewards(&user), 10_000_000);

    // Update rate to 2_500_000; prior 10_000_000 must be checkpointed
    staking.update_reward_rate(&2_500_000);
    assert_eq!(staking.get_reward_rate(), 2_500_000);

    // 4 more seconds at 2_500_000 = 10_000_000 => 20_000_000 total
    env.ledger().with_mut(|li| {
        li.timestamp = 1_014;
    });
    assert_eq!(staking.calculate_rewards(&user), 20_000_000);
}

#[test]
fn test_update_reward_rate_validates_rate_and_auth() {
    let (env, staking, _admin, _user1, _user2) = setup();

    let zero_err = staking.try_update_reward_rate(&0).unwrap_err().unwrap();
    assert_eq!(zero_err, StakingError::InvalidDuration.into());

    let high_err = staking
        .try_update_reward_rate(&(1_000_000_000_000_000 + 1))
        .unwrap_err()
        .unwrap();
    assert_eq!(high_err, StakingError::RewardRateTooHigh.into());

    env.mock_auths(&[]);
    let auth_err = staking.try_update_reward_rate(&500);
    assert!(auth_err.is_err());
}

#[test]
fn test_withdraw_rewards_transfers_and_validates() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let recipient = Address::generate(&env);
    let nft = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let reward_token = env
        .register_stellar_asset_contract_v2(token_admin)
        .address();

    let staking_id = env.register_contract(None, crate::NftStaking);
    let staking = NftStakingClient::new(&env, &staking_id);
    staking.init(&admin, &nft, &reward_token, &1_000_000i128);

    StellarAssetClient::new(&env, &reward_token).mint(&staking_id, &5_000);

    // Invalid amount rejected
    let zero_err = staking
        .try_withdraw_rewards(&recipient, &0)
        .unwrap_err()
        .unwrap();
    assert_eq!(zero_err, StakingError::InvalidAmount.into());

    // Insufficient balance rejected
    let low_err = staking
        .try_withdraw_rewards(&recipient, &6_000)
        .unwrap_err()
        .unwrap();
    assert_eq!(low_err, StakingError::InsufficientRewardBalance.into());

    // Valid withdrawal transfers tokens
    staking.withdraw_rewards(&recipient, &3_000);
    let tc = TokenClient::new(&env, &reward_token);
    assert_eq!(tc.balance(&recipient), 3_000);
    assert_eq!(tc.balance(&staking_id), 2_000);

    // Non-admin rejected
    env.mock_auths(&[]);
    assert!(staking.try_withdraw_rewards(&recipient, &1_000).is_err());
}

#[test]
fn test_ttl_extended_on_total_staked_and_reward_config_reads() {
    use crate::storage::{DataKey, LEDGER_TTL_BUMP};
    use soroban_sdk::testutils::storage::Persistent as _;

    let (env, staking, _admin, _user1, _user2) = setup();
    env.ledger().with_mut(|li| {
        li.sequence_number += 350_000;
    });

    assert_eq!(staking.get_reward_rate(), 1_000_000);
    assert_eq!(staking.total_staked(), 0);

    env.as_contract(&staking.address, || {
        assert!(env.storage().persistent().get_ttl(&DataKey::RewardConfig) >= LEDGER_TTL_BUMP);
    });
}
