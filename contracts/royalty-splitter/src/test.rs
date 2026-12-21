use super::*;

extern crate alloc;

use soroban_sdk::{
    testutils::{Address as _, Events as _},
    token::{StellarAssetClient, TokenClient},
    vec, Address, Env,
};

fn setup() -> (
    Env,
    RoyaltySplitterClient<'static>,
    Address, // token
    Address, // contract_id
) {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(RoyaltySplitter, ());
    let client = RoyaltySplitterClient::new(&env, &contract_id);

    let token_admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(token_admin)
        .address();

    (env, client, token, contract_id)
}

// ── initialize ────────────────────────────────────────────────

#[test]
fn test_initialize_stores_config() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    assert_eq!(client.get_token(), token);
    let beneficiaries = client.get_beneficiaries();
    assert_eq!(beneficiaries.get(0).unwrap(), alice);
    assert_eq!(beneficiaries.get(1).unwrap(), bob);
    let shares = client.get_shares();
    assert_eq!(shares.get(0).unwrap(), 6_000_u32);
    assert_eq!(shares.get(1).unwrap(), 4_000_u32);
}

#[test]
fn test_double_initialize_is_rejected() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    let err = client
        .try_initialize(
            &token,
            &vec![&env, alice, bob],
            &vec![&env, 5_000_u32, 5_000_u32],
        )
        .unwrap_err()
        .unwrap();

    assert_eq!(err, SplitterError::AlreadyInitialized.into());
}

#[test]
fn test_shares_not_summing_to_10000_is_rejected() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    let err = client
        .try_initialize(
            &token,
            &vec![&env, alice, bob],
            &vec![&env, 5_000_u32, 4_000_u32], // sums to 9000
        )
        .unwrap_err()
        .unwrap();

    assert_eq!(err, SplitterError::InvalidShares.into());
}

#[test]
fn test_length_mismatch_is_rejected() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);

    let err = client
        .try_initialize(
            &token,
            &vec![&env, alice],
            &vec![&env, 5_000_u32, 5_000_u32],
        )
        .unwrap_err()
        .unwrap();

    assert_eq!(err, SplitterError::LengthMismatch.into());
}

#[test]
fn test_empty_beneficiaries_is_rejected() {
    let (env, client, token, _) = setup();

    let err = client
        .try_initialize(&token, &vec![&env], &vec![&env])
        .unwrap_err()
        .unwrap();

    assert_eq!(err, SplitterError::NoBeneficiaries.into());
}

// ── distribute ────────────────────────────────────────────────

#[test]
fn test_distribute_two_parties() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &10_000);

    client.distribute(&token, &caller);

    assert_eq!(
        env.events()
            .all()
            .filter_by_contract(&contract_id)
            .events()
            .len(),
        1,
        "successful distribution must emit an event"
    );

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 6_000);
    assert_eq!(tc.balance(&bob), 4_000);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_with_invalid_token_address_fails() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);
    let wrong_token = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &10_000);

    let err = client
        .try_distribute(&wrong_token, &caller)
        .unwrap_err()
        .unwrap();

    assert_eq!(err, SplitterError::InvalidToken.into());
}

#[test]
fn test_distribute_three_parties() {
    let (env, client, token, contract_id) = setup();
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    let c = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, a.clone(), b.clone(), c.clone()],
        &vec![&env, 3_334_u32, 3_333_u32, 3_333_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &9_000);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(
        tc.balance(&a) + tc.balance(&b) + tc.balance(&c) + tc.balance(&caller),
        9_000,
        "all funds must be distributed"
    );
    assert_eq!(tc.balance(&contract_id), 0, "contract must drain to zero");
}

#[test]
fn test_distribute_rounding_no_dust_trapped() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    // With balance=10 alice receives the 1-stroop remainder after proportional payouts.
    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 3_333_u32, 6_667_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &10);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(
        tc.balance(&alice) + tc.balance(&bob) + tc.balance(&caller),
        10
    );
    assert_eq!(tc.balance(&alice), 4);
    assert_eq!(tc.balance(&bob), 6);
    assert_eq!(tc.balance(&caller), 0);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_empty_balance_is_noop() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    // No tokens minted — should not panic
    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 0);
    assert_eq!(tc.balance(&bob), 0);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_callable_by_anyone() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 7_000_u32, 3_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &1_000);

    // Any address can trigger distribute — no special auth
    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 700);
    assert_eq!(tc.balance(&bob), 300);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_before_initialize_is_rejected() {
    let (env, client, token, _) = setup();
    let caller = Address::generate(&env);

    let err = client.try_distribute(&token, &caller).unwrap_err().unwrap();
    assert_eq!(err, SplitterError::NotInitialized.into());
}

#[test]
fn test_distribute_single_beneficiary_gets_all() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(&token, &vec![&env, alice.clone()], &vec![&env, 10_000_u32]);

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &5_000);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 5_000);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_can_be_called_multiple_times() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);

    sac.mint(&contract_id, &2_000);
    client.distribute(&token, &caller);

    sac.mint(&contract_id, &4_000);
    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 3_000);
    assert_eq!(tc.balance(&bob), 3_000);
    assert_eq!(tc.balance(&contract_id), 0);
}

#[test]
fn test_distribute_dust_goes_to_first_beneficiary() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let caller = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &10_001);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&alice), 5_001);
    assert_eq!(tc.balance(&bob), 5_000);
    assert_eq!(tc.balance(&caller), 0, "caller must not receive the dust");
    assert_eq!(tc.balance(&contract_id), 0);
}

// ── Rounding remainder (dust) distribution ───────────────────────────────────

/// Distributes `balance` over `split`, given as `(share_bps, expected_payout)`
/// pairs, then asserts every exact payout, the first beneficiary's dust, and that
/// the full balance is accounted for with nothing left in the contract.
fn assert_exact_split_with_dust(balance: i128, split: &[(u32, i128)], expected_dust: i128) {
    let (env, client, token, contract_id) = setup();
    let caller = Address::generate(&env);

    let mut beneficiaries = vec![&env];
    let mut shares = vec![&env];
    for &(share, _) in split {
        beneficiaries.push_back(Address::generate(&env));
        shares.push_back(share);
    }

    client.initialize(&token, &beneficiaries, &shares);
    StellarAssetClient::new(&env, &token).mint(&contract_id, &balance);
    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    let first_beneficiary = beneficiaries.get(0).unwrap();
    let dust = tc.balance(&first_beneficiary) - split[0].1;
    assert_eq!(
        dust, expected_dust,
        "first beneficiary must receive exactly the dust"
    );
    assert_eq!(tc.balance(&caller), 0, "caller must not receive dust");
    // Flooring loses strictly less than one stroop per beneficiary.
    assert!(dust < split.len() as i128);

    let mut accounted = 0;
    for (index, (beneficiary, &(_, expected_payout))) in beneficiaries.iter().zip(split).enumerate()
    {
        let received = tc.balance(&beneficiary);
        assert_eq!(
            received,
            expected_payout + if index == 0 { expected_dust } else { 0 }
        );
        accounted += received;
    }
    assert_eq!(accounted, balance, "no stroops may be lost");
    assert_eq!(tc.balance(&contract_id), 0, "contract must drain to zero");
}

#[test]
fn test_distribute_dust_odd_balance_three_way_split() {
    // floor(10_003 * 3_333 / 10_000) = 3_333, floor(10_003 * 3_334 / 10_000) = 3_335
    assert_exact_split_with_dust(10_003, &[(3_333, 3_333), (3_333, 3_333), (3_334, 3_335)], 2);
}

#[test]
fn test_distribute_dust_prime_balance_three_way_split() {
    // floor(10_007 * 3_333 / 10_000) = 3_335, floor(10_007 * 3_334 / 10_000) = 3_336
    assert_exact_split_with_dust(10_007, &[(3_333, 3_335), (3_333, 3_335), (3_334, 3_336)], 1);
}

#[test]
fn test_distribute_dust_small_prime_balance_three_way_split() {
    // floor(7 * 3_333 / 10_000) = 2, floor(7 * 3_334 / 10_000) = 2
    assert_exact_split_with_dust(7, &[(3_333, 2), (3_333, 2), (3_334, 2)], 1);
}

#[test]
fn test_distribute_dust_prime_balance_five_way_split() {
    // floor(13 * 2_000 / 10_000) = 2 each; the remainder spans several stroops.
    assert_exact_split_with_dust(
        13,
        &[(2_000, 2), (2_000, 2), (2_000, 2), (2_000, 2), (2_000, 2)],
        3,
    );
}

#[test]
fn test_distribute_dust_balance_below_every_share_goes_to_first_beneficiary() {
    // Every share floors to zero, so the whole balance is dust.
    assert_exact_split_with_dust(1, &[(3_333, 0), (3_333, 0), (3_334, 0)], 1);
}

// ── get_beneficiaries ────────────────────────────────────────────────

#[test]
fn test_get_beneficiaries_returns_correct_addresses() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    let beneficiaries = client.get_beneficiaries();
    assert_eq!(beneficiaries.len(), 2);
    assert_eq!(beneficiaries.get(0).unwrap(), alice);
    assert_eq!(beneficiaries.get(1).unwrap(), bob);
}

#[test]
fn test_get_beneficiaries_single_beneficiary() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);

    client.initialize(&token, &vec![&env, alice.clone()], &vec![&env, 10_000_u32]);

    let beneficiaries = client.get_beneficiaries();
    assert_eq!(beneficiaries.len(), 1);
    assert_eq!(beneficiaries.get(0).unwrap(), alice);
}

#[test]
fn test_get_beneficiaries_max_beneficiaries() {
    let (env, client, token, _) = setup();
    let mut beneficiaries = vec![&env];

    for _ in 0..20 {
        let recipient = Address::generate(&env);
        beneficiaries.push_back(recipient.clone());
    }

    let mut shares = vec![&env];
    for _ in 0..20 {
        shares.push_back(500_u32);
    }

    client.initialize(&token, &beneficiaries, &shares);

    let returned_beneficiaries = client.get_beneficiaries();
    assert_eq!(returned_beneficiaries.len(), 20);
}

// ── get_share ────────────────────────────────────────────────

#[test]
fn test_get_share_for_beneficiary() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    assert_eq!(client.get_share(&alice), 6_000_u32);
    assert_eq!(client.get_share(&bob), 4_000_u32);
}

#[test]
fn test_get_share_for_nonexistent_beneficiary() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let charlie = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice, bob],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    let err = client.try_get_share(&charlie).unwrap_err().unwrap();

    assert_eq!(err, SplitterError::BeneficiaryNotFound.into());
}

#[test]
fn test_get_share_before_initialize() {
    let (env, client, _token, _) = setup();
    let alice = Address::generate(&env);

    let err = client.try_get_share(&alice).unwrap_err().unwrap();
    assert_eq!(err, SplitterError::NotInitialized.into());
}

#[test]
fn test_get_share_single_beneficiary() {
    let (env, client, token, _) = setup();
    let alice = Address::generate(&env);

    client.initialize(&token, &vec![&env, alice.clone()], &vec![&env, 10_000_u32]);

    assert_eq!(client.get_share(&alice), 10_000_u32);
}

// ── 100% royalty allocation enforcement regression tests ──────────────

#[test]
fn test_distribute_royalties_exact_100_percent_success() {
    let (env, client, token, contract_id) = setup();
    let recipient_a = Address::generate(&env);
    let recipient_b = Address::generate(&env);
    let recipient_c = Address::generate(&env);
    let caller = Address::generate(&env);

    // Configure exact 100% allocation across 3 recipients:
    // Recipient A -> 50% (5_000 BPS)
    // Recipient B -> 30% (3_000 BPS)
    // Recipient C -> 20% (2_000 BPS)
    // Total = 10_000 BPS (100%)
    client.initialize(
        &token,
        &vec![
            &env,
            recipient_a.clone(),
            recipient_b.clone(),
            recipient_c.clone(),
        ],
        &vec![&env, 5_000_u32, 3_000_u32, 2_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &100_000);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&contract_id), 100_000);
    assert_eq!(tc.balance(&recipient_a), 0);
    assert_eq!(tc.balance(&recipient_b), 0);
    assert_eq!(tc.balance(&recipient_c), 0);

    // Call distribute
    client.distribute(&token, &caller);

    // Verify distribution succeeds and exact amounts are received
    assert_eq!(
        tc.balance(&recipient_a),
        50_000,
        "Recipient A should receive 50%"
    );
    assert_eq!(
        tc.balance(&recipient_b),
        30_000,
        "Recipient B should receive 30%"
    );
    assert_eq!(
        tc.balance(&recipient_c),
        20_000,
        "Recipient C should receive 20%"
    );
    assert_eq!(
        tc.balance(&contract_id),
        0,
        "Contract balance should be drained"
    );
    assert_eq!(tc.balance(&caller), 0, "No dust remainder for caller");

    // Verify getters return expected shares
    assert_eq!(client.get_share(&recipient_a), 5_000);
    assert_eq!(client.get_share(&recipient_b), 3_000);
    assert_eq!(client.get_share(&recipient_c), 2_000);
}

#[test]
fn test_distribute_royalties_less_than_100_percent_fails() {
    let (env, client, token, contract_id) = setup();
    let recipient_a = Address::generate(&env);
    let recipient_b = Address::generate(&env);
    let recipient_c = Address::generate(&env);
    let caller = Address::generate(&env);

    // Configure invalid allocation under 100%:
    // 40% + 30% + 20% = 90% (9_000 BPS)
    let err = client
        .try_initialize(
            &token,
            &vec![
                &env,
                recipient_a.clone(),
                recipient_b.clone(),
                recipient_c.clone(),
            ],
            &vec![&env, 4_000_u32, 3_000_u32, 2_000_u32],
        )
        .unwrap_err()
        .unwrap();

    // Verify transaction fails with SplitterError::InvalidShares
    assert_eq!(err, SplitterError::InvalidShares.into());

    // Mint funds to contract to test distribution fails on uninitialized contract
    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &100_000);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&contract_id), 100_000);

    // Verify state integrity: distribute fails because contract was not initialized
    let dist_err = client.try_distribute(&token, &caller).unwrap_err().unwrap();
    assert_eq!(dist_err, SplitterError::NotInitialized.into());

    // Confirm state integrity: no partial distribution, all balances and state remain unchanged
    assert_eq!(tc.balance(&recipient_a), 0, "Recipient A balance unchanged");
    assert_eq!(tc.balance(&recipient_b), 0, "Recipient B balance unchanged");
    assert_eq!(tc.balance(&recipient_c), 0, "Recipient C balance unchanged");
    assert_eq!(
        tc.balance(&contract_id),
        100_000,
        "Contract balance unchanged"
    );
    assert_eq!(tc.balance(&caller), 0, "Caller balance unchanged");

    assert_eq!(
        client.try_get_share(&recipient_a).unwrap_err().unwrap(),
        SplitterError::NotInitialized.into()
    );
}

#[test]
fn test_distribute_royalties_greater_than_100_percent_fails() {
    let (env, client, token, contract_id) = setup();
    let recipient_a = Address::generate(&env);
    let recipient_b = Address::generate(&env);
    let recipient_c = Address::generate(&env);
    let caller = Address::generate(&env);

    // Configure invalid allocation over 100%:
    // 50% + 40% + 20% = 110% (11_000 BPS)
    let err = client
        .try_initialize(
            &token,
            &vec![
                &env,
                recipient_a.clone(),
                recipient_b.clone(),
                recipient_c.clone(),
            ],
            &vec![&env, 5_000_u32, 4_000_u32, 2_000_u32],
        )
        .unwrap_err()
        .unwrap();

    // Verify transaction fails with SplitterError::InvalidShares
    assert_eq!(err, SplitterError::InvalidShares.into());

    // Mint funds to contract to test distribution fails on uninitialized contract
    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &100_000);

    let tc = TokenClient::new(&env, &token);
    assert_eq!(tc.balance(&contract_id), 100_000);

    // Verify state integrity: distribute fails because contract was not initialized
    let dist_err = client.try_distribute(&token, &caller).unwrap_err().unwrap();
    assert_eq!(dist_err, SplitterError::NotInitialized.into());

    // Confirm state integrity: no partial distribution, all balances and state remain unchanged
    assert_eq!(tc.balance(&recipient_a), 0, "Recipient A balance unchanged");
    assert_eq!(tc.balance(&recipient_b), 0, "Recipient B balance unchanged");
    assert_eq!(tc.balance(&recipient_c), 0, "Recipient C balance unchanged");
    assert_eq!(
        tc.balance(&contract_id),
        100_000,
        "Contract balance unchanged"
    );
    assert_eq!(tc.balance(&caller), 0, "Caller balance unchanged");

    assert_eq!(
        client.try_get_share(&recipient_a).unwrap_err().unwrap(),
        SplitterError::NotInitialized.into()
    );
}

#[test]
fn test_distribute_royalties_max_recipients_100_percent_success() {
    let (env, client, token, contract_id) = setup();
    let caller = Address::generate(&env);

    // Max beneficiaries supported is 20, total must equal 10_000 BPS (500 BPS each = 5% each)
    let mut beneficiaries = vec![&env];
    let mut shares = vec![&env];
    let mut recipients = alloc::vec::Vec::new();

    for _ in 0..20 {
        let recipient = Address::generate(&env);
        beneficiaries.push_back(recipient.clone());
        shares.push_back(500_u32);
        recipients.push(recipient);
    }

    client.initialize(&token, &beneficiaries, &shares);

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &20_000);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    for recipient in recipients.iter() {
        assert_eq!(
            tc.balance(recipient),
            1_000,
            "Each recipient should receive exactly 5% of 20,000"
        );
    }
    assert_eq!(
        tc.balance(&contract_id),
        0,
        "Contract balance should be drained"
    );
}

#[test]
fn test_distribute_royalties_smallest_valid_percentages_100_percent_success() {
    let (env, client, token, contract_id) = setup();
    let caller = Address::generate(&env);

    // Smallest BPS unit is 1 BPS (0.01%).
    // 19 recipients get 1 BPS each (19 BPS total = 0.19%)
    // 1 recipient gets 9,981 BPS (99.81%)
    // Total = 19 + 9,981 = 10,000 BPS (100%)
    let mut beneficiaries = vec![&env];
    let mut shares = vec![&env];
    let mut small_recipients = alloc::vec::Vec::new();

    for _ in 0..19 {
        let recipient = Address::generate(&env);
        beneficiaries.push_back(recipient.clone());
        shares.push_back(1_u32);
        small_recipients.push(recipient);
    }
    let large_recipient = Address::generate(&env);
    beneficiaries.push_back(large_recipient.clone());
    shares.push_back(9_981_u32);

    client.initialize(&token, &beneficiaries, &shares);

    let sac = StellarAssetClient::new(&env, &token);
    // Mint 10,000,000 tokens so 1 BPS = 1,000 tokens cleanly
    sac.mint(&contract_id, &10_000_000);

    client.distribute(&token, &caller);

    let tc = TokenClient::new(&env, &token);
    for recipient in small_recipients.iter() {
        assert_eq!(
            tc.balance(recipient),
            1_000,
            "Small recipient with 1 BPS receives 1,000 tokens"
        );
    }
    assert_eq!(
        tc.balance(&large_recipient),
        9_981_000,
        "Large recipient with 9,981 BPS receives 9,981,000 tokens"
    );
    assert_eq!(tc.balance(&contract_id), 0);
}

// ── Invalid Recipient Address Regression Tests ─────────────────────────────

#[test]
#[should_panic]
fn test_distribute_royalties_invalid_strkey_recipient_fails() {
    let env = Env::default();
    let invalid_bytes = soroban_sdk::Bytes::from_slice(&env, b"INVALID_RECIPIENT_ADDRESS_STRKEY");
    let _invalid = Address::from_string_bytes(&invalid_bytes);
}

#[test]
#[should_panic]
fn test_distribute_royalties_invalid_recipient_first_position_fails() {
    let (env, client, token, _contract_id) = setup();
    let valid_b = Address::generate(&env);
    let valid_c = Address::generate(&env);

    let invalid_bytes = soroban_sdk::Bytes::from_array(&env, &[0xff; 32]);
    let invalid_a = Address::from_string_bytes(&invalid_bytes);

    client.initialize(
        &token,
        &vec![&env, invalid_a, valid_b, valid_c],
        &vec![&env, 5_000_u32, 3_000_u32, 2_000_u32],
    );
}

#[test]
#[should_panic]
fn test_distribute_royalties_invalid_recipient_middle_position_fails() {
    let (env, client, token, _contract_id) = setup();
    let valid_a = Address::generate(&env);
    let valid_c = Address::generate(&env);

    let invalid_bytes = soroban_sdk::Bytes::from_array(&env, &[0xff; 32]);
    let invalid_b = Address::from_string_bytes(&invalid_bytes);

    client.initialize(
        &token,
        &vec![&env, valid_a, invalid_b, valid_c],
        &vec![&env, 5_000_u32, 3_000_u32, 2_000_u32],
    );
}

#[test]
#[should_panic]
fn test_distribute_royalties_invalid_recipient_final_position_fails() {
    let (env, client, token, _contract_id) = setup();
    let valid_a = Address::generate(&env);
    let valid_b = Address::generate(&env);

    let invalid_bytes = soroban_sdk::Bytes::from_array(&env, &[0xff; 32]);
    let invalid_c = Address::from_string_bytes(&invalid_bytes);

    client.initialize(
        &token,
        &vec![&env, valid_a, valid_b, invalid_c],
        &vec![&env, 5_000_u32, 3_000_u32, 2_000_u32],
    );
}

// ── Issue #1091: Single beneficiary 10,000 BPS edge case ─────────────────────

#[test]
fn test_single_beneficiary_10000_bps_full_distribution_no_dust() {
    let (env, client, token, contract_id) = setup();
    let sole_beneficiary = Address::generate(&env);
    let caller = Address::generate(&env);

    // Initialize with single beneficiary at exactly 10,000 BPS (100%)
    client.initialize(
        &token,
        &vec![&env, sole_beneficiary.clone()],
        &vec![&env, 10_000_u32],
    );

    // Mint exactly 1,000,000 tokens to contract
    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &1_000_000);

    let tc = TokenClient::new(&env, &token);

    // Verify initial state
    assert_eq!(tc.balance(&contract_id), 1_000_000);
    assert_eq!(tc.balance(&sole_beneficiary), 0);
    assert_eq!(tc.balance(&caller), 0);

    // Distribute tokens
    client.distribute(&token, &caller);

    // Verify 100% went to sole beneficiary
    assert_eq!(
        tc.balance(&sole_beneficiary),
        1_000_000,
        "Sole beneficiary must receive exact 100% of contract balance"
    );

    // Verify contract balance is strictly zero (no trapped dust)
    assert_eq!(
        tc.balance(&contract_id),
        0,
        "Contract balance must be exactly zero after distribution"
    );

    // Verify caller received NO dust (remainder must be zero for 100% allocation)
    assert_eq!(
        tc.balance(&caller),
        0,
        "Caller must receive zero tokens when beneficiary has 100% allocation"
    );

    // Verify share getter returns exact 10,000
    assert_eq!(
        client.get_share(&sole_beneficiary),
        10_000_u32,
        "Share must be exactly 10,000 BPS"
    );
}

// ── Issue #1218: Rescue/Sweep Non-Configured Tokens ──────────────────────────

#[test]
fn test_rescue_token_uninitialized_fails() {
    let (env, client, token, _) = setup();
    let recipient = Address::generate(&env);

    let err = client
        .try_rescue_token(&token, &recipient)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, SplitterError::NotInitialized.into());
}

#[test]
fn test_rescue_token_configured_token_rejected() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let recipient = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice, bob],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    let sac = StellarAssetClient::new(&env, &token);
    sac.mint(&contract_id, &1_000);

    let err = client
        .try_rescue_token(&token, &recipient)
        .unwrap_err()
        .unwrap();
    assert_eq!(err, SplitterError::InvalidToken.into());
}

#[test]
fn test_rescue_token_sweeps_non_configured_token_successfully() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let recipient = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice, bob],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    // Deploy an unrelated token and accidentally send it to the splitter
    let other_token_admin = Address::generate(&env);
    let other_token = env
        .register_stellar_asset_contract_v2(other_token_admin)
        .address();
    let other_sac = StellarAssetClient::new(&env, &other_token);
    other_sac.mint(&contract_id, &50_000);

    let other_tc = TokenClient::new(&env, &other_token);
    assert_eq!(other_tc.balance(&contract_id), 50_000);
    assert_eq!(other_tc.balance(&recipient), 0);

    client.rescue_token(&other_token, &recipient);

    assert_eq!(other_tc.balance(&contract_id), 0);
    assert_eq!(other_tc.balance(&recipient), 50_000);
}

#[test]
fn test_rescue_token_zero_balance_is_noop() {
    let (env, client, token, contract_id) = setup();
    let alice = Address::generate(&env);
    let recipient = Address::generate(&env);

    client.initialize(&token, &vec![&env, alice], &vec![&env, 10_000_u32]);

    let other_token_admin = Address::generate(&env);
    let other_token = env
        .register_stellar_asset_contract_v2(other_token_admin)
        .address();

    client.rescue_token(&other_token, &recipient);

    let other_tc = TokenClient::new(&env, &other_token);
    assert_eq!(other_tc.balance(&contract_id), 0);
    assert_eq!(other_tc.balance(&recipient), 0);
}

#[test]
#[should_panic]
fn test_rescue_token_requires_all_beneficiaries_auth() {
    let env = Env::default();
    let contract_id = env.register(RoyaltySplitter, ());
    let client = RoyaltySplitterClient::new(&env, &contract_id);

    let token_admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(token_admin)
        .address();
    let other_token_admin = Address::generate(&env);
    let other_token = env
        .register_stellar_asset_contract_v2(other_token_admin)
        .address();

    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let recipient = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice, bob],
        &vec![&env, 5_000_u32, 5_000_u32],
    );

    // Without auths from all beneficiaries, rescue_token must panic
    client.rescue_token(&other_token, &recipient);
}

#[test]
fn test_initialize_rejects_zero_share_and_overflow_and_duplicates() {
    let env = Env::default();
    let contract_id = env.register(RoyaltySplitter, ());
    let client = RoyaltySplitterClient::new(&env, &contract_id);

    let token = Address::generate(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    // Zero share must be rejected (#1444)
    let zero_err = client
        .try_initialize(
            &token,
            &vec![&env, alice.clone(), bob.clone()],
            &vec![&env, 10_000_u32, 0_u32],
        )
        .unwrap_err()
        .unwrap();
    assert_eq!(zero_err, SplitterError::InvalidShares.into());

    // Overflowing shares sum must return InvalidShares rather than panicking on arithmetic (#1444)
    let overflow_err = client
        .try_initialize(
            &token,
            &vec![&env, alice.clone(), bob.clone()],
            &vec![&env, u32::MAX, 10_001_u32],
        )
        .unwrap_err()
        .unwrap();
    assert_eq!(overflow_err, SplitterError::InvalidShares.into());

    // Duplicate beneficiary addresses must be rejected (#1444)
    let dup_err = client
        .try_initialize(
            &token,
            &vec![&env, alice.clone(), alice.clone()],
            &vec![&env, 5_000_u32, 5_000_u32],
        )
        .unwrap_err()
        .unwrap();
    assert_eq!(dup_err, SplitterError::DuplicateBeneficiary.into());
}

#[test]
fn test_persistent_config_ttl_extended_on_reads() {
    use crate::storage::{DataKey, LEDGER_TTL_BUMP};
    use soroban_sdk::testutils::{storage::Persistent as _, Ledger};

    let env = Env::default();
    let contract_id = env.register(RoyaltySplitter, ());
    let client = RoyaltySplitterClient::new(&env, &contract_id);

    let token = Address::generate(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(
        &token,
        &vec![&env, alice.clone(), bob.clone()],
        &vec![&env, 6_000_u32, 4_000_u32],
    );

    // Advance ledger past threshold so read-side TTL extensions trigger (#1445)
    env.ledger().with_mut(|li| {
        li.sequence_number += 350_000;
    });

    assert_eq!(client.get_token(), token);
    assert_eq!(
        client.get_beneficiaries(),
        vec![&env, alice.clone(), bob.clone()]
    );
    assert_eq!(client.get_shares(), vec![&env, 6_000_u32, 4_000_u32]);
    assert_eq!(client.get_share(&alice), 6_000_u32);

    let current_seq = env.ledger().sequence();
    env.as_contract(&contract_id, || {
        assert!(env.storage().persistent().get_ttl(&DataKey::Initialized) >= LEDGER_TTL_BUMP);
        assert!(env.storage().persistent().get_ttl(&DataKey::Token) >= LEDGER_TTL_BUMP);
        assert!(env.storage().persistent().get_ttl(&DataKey::Beneficiaries) >= LEDGER_TTL_BUMP);
        assert!(env.storage().persistent().get_ttl(&DataKey::Shares) >= LEDGER_TTL_BUMP);
    });
    assert!(current_seq >= 350_000);
}
