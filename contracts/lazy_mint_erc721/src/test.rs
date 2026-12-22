use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, BytesN, Env, String,
};

use crate::{DataKey, Error, LazyMint721, LazyMint721Client};

#[path = "contract.rs"]
mod contract_type;

fn setup_test() -> (Env, LazyMint721Client<'static>, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(LazyMint721, ());
    let client = LazyMint721Client::new(&env, &contract_id);
    let creator = Address::generate(&env);

    (env, client, creator)
}

#[test]
fn test_transfer_with_missing_balance_returns_error() {
    let (env, client, creator) = setup_test();

    // Initialize the contract
    let pubkey = BytesN::from_array(&env, &[0u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    // We manually set the Alice as owner in storage to simulate a state bug where
    // balance isn't incremented but ownership is recorded.
    env.as_contract(&client.address, || {
        env.storage().persistent().set(&DataKey::Owner(1), &alice);
        // We explicitly DO NOT set Alice's balance. It is missing.
    });

    // Try to transfer
    // Since Alice has no balance (is missing in storage), it should return an error
    // instead of silently succeeding and underflowing.
    let result = client.try_transfer(&alice, &bob, &1);

    assert_eq!(result, Err(Ok(Error::NotOwner)));
}

// ─── Signature Verification Error Handling Tests ─────────────────────────────

#[test]
fn test_invalid_signature_returns_proper_error() {
    let (env, client, creator) = setup_test();

    // Initialize the contract
    let pubkey = BytesN::from_array(&env, &[1u8; 32]); // Non-zero pubkey
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    // Create a voucher with valid data
    let voucher = crate::MintVoucher {
        token_id: 1,
        price: 100,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://test-uri"),
        uri_hash: BytesN::from_array(&env, &[0u8; 32]),
        valid_until: u64::MAX,
    };

    // Create an invalid signature (all zeros)
    let invalid_signature = BytesN::from_array(&env, &[0u8; 64]);

    // Try to redeem with invalid signature
    let result = client.try_redeem(&buyer, &voucher, &invalid_signature);

    // Should return an error (host abort from ed25519_verify)
    assert!(result.is_err());
}

#[test]
fn test_wrong_signature_format_returns_proper_error() {
    let (env, client, creator) = setup_test();

    // Initialize the contract
    let pubkey = BytesN::from_array(&env, &[2u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    // Create a voucher
    let voucher = crate::MintVoucher {
        token_id: 2,
        price: 200,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://test-uri-2"),
        uri_hash: BytesN::from_array(&env, &[1u8; 32]),
        valid_until: u64::MAX,
    };

    // Create a signature with wrong format (random bytes)
    let wrong_signature = BytesN::from_array(&env, &[255u8; 64]);

    // Try to redeem with wrong signature format
    let result = client.try_redeem(&buyer, &voucher, &wrong_signature);

    // Should return an error (host abort from ed25519_verify)
    assert!(result.is_err());
}

#[test]
fn test_signature_for_wrong_voucher_data_returns_proper_error() {
    let (env, client, creator) = setup_test();

    // Initialize the contract
    let pubkey = BytesN::from_array(&env, &[3u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    // Create original voucher
    let _original_voucher = crate::MintVoucher {
        token_id: 3,
        price: 300,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://test-uri-3"),
        uri_hash: BytesN::from_array(&env, &[2u8; 32]),
        valid_until: u64::MAX,
    };

    // Create modified voucher (different token_id)
    let modified_voucher = crate::MintVoucher {
        token_id: 999, // Different token_id
        price: 300,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://test-uri-3"),
        uri_hash: BytesN::from_array(&env, &[2u8; 32]),
        valid_until: u64::MAX,
    };

    // Use signature from original voucher but with modified voucher data
    // This would be a valid signature for the original voucher but invalid for the modified one
    let signature_for_original = BytesN::from_array(&env, &[42u8; 64]);

    // Try to redeem modified voucher with signature from original voucher
    let result = client.try_redeem(&buyer, &modified_voucher, &signature_for_original);

    // Should return an error (host abort from ed25519_verify)
    assert!(result.is_err());
}

#[test]
fn test_graceful_signature_error_handling_with_payment() {
    let (env, client, creator) = setup_test();

    // Initialize the contract
    let pubkey = BytesN::from_array(&env, &[4u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    // Create a voucher with non-zero price
    let voucher = crate::MintVoucher {
        token_id: 4,
        price: 500, // Non-zero price
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://test-uri-4"),
        uri_hash: BytesN::from_array(&env, &[3u8; 32]),
        valid_until: u64::MAX,
    };

    // Create an invalid signature
    let invalid_signature = BytesN::from_array(&env, &[99u8; 64]);

    // Try to redeem with invalid signature and payment
    let result = client.try_redeem(&buyer, &voucher, &invalid_signature);

    // Should return an error (host abort from ed25519_verify)
    // Error happens before payment transfer — safe
    assert!(result.is_err());
}

#[test]
fn test_transfer_with_zero_balance_returns_error() {
    let (env, client, creator) = setup_test();

    let pubkey = BytesN::from_array(&env, &[0u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    env.as_contract(&client.address, || {
        env.storage().persistent().set(&DataKey::Owner(1), &alice);
        // Explicitly set Alice's balance to 0
        env.storage()
            .persistent()
            .set(&DataKey::BalanceOf(alice.clone()), &0u64);
    });

    let result = client.try_transfer(&alice, &bob, &1);

    assert_eq!(result, Err(Ok(Error::NotOwner)));
}

#[test]
fn test_voucher_expired_returns_proper_error() {
    let (env, client, creator) = setup_test();

    let pubkey = BytesN::from_array(&env, &[5u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Expiry Test"),
        &String::from_str(&env, "EXP"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    env.ledger().with_mut(|li| li.sequence_number = 100);

    let voucher = crate::MintVoucher {
        token_id: 1,
        price: 0,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://expired"),
        uri_hash: BytesN::from_array(&env, &[5u8; 32]),
        valid_until: 50,
    };

    let signature = BytesN::from_array(&env, &[0u8; 64]);

    let result = client.try_redeem(&buyer, &voucher, &signature);

    assert_eq!(result, Err(Ok(Error::VoucherExpired)));
}

#[test]
fn update_royalty_changes_receiver_and_bps() {
    let (env, client, creator) = setup_test();
    let pubkey = BytesN::from_array(&env, &[0u8; 32]);
    let royalty_receiver = Address::generate(&env);

    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &500u32,
        &royalty_receiver,
    );

    let new_receiver = Address::generate(&env);
    client.update_royalty(&new_receiver, &250u32);
    let (recv, bps) = client.royalty_info();
    assert_eq!(recv, new_receiver);
    assert_eq!(bps, 250u32);
}

#[test]
fn update_royalty_fails_if_not_creator() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);

    let contract_id = env.register(LazyMint721, ());
    let client = LazyMint721Client::new(&env, &contract_id);

    let creator = Address::generate(&env);
    let pubkey = BytesN::from_array(&env, &[0u8; 32]);
    let royalty_receiver = Address::generate(&env);

    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Token Name"),
        &String::from_str(&env, "TKN"),
        &1000u64,
        &500u32,
        &royalty_receiver,
    );

    let new_receiver = Address::generate(&env);
    let result = client.try_update_royalty(&new_receiver, &250u32);
    assert!(result.is_err());
}

// ─── Issue #835: contract_type ──────────────────────────────────────────────

#[test]
fn contract_type_returns_lazy_mint_identifier() {
    let env = Env::default();
    let id = env.register(contract_type::LazyMintErc721Contract, ());
    let client = contract_type::LazyMintErc721ContractClient::new(&env, &id);

    assert_eq!(
        client.contract_type(),
        String::from_str(&env, "lazy_mint_erc721")
    );
}

#[test]
fn test_voucher_verification_tampered_fields_rejected_issue_1098() {
    let (env, client, creator) = setup_test();

    let pubkey = BytesN::from_array(&env, &[9u8; 32]);
    let royalty_receiver = Address::generate(&env);
    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Test NFT"),
        &String::from_str(&env, "TNFT"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);

    // Tampered voucher with modified token_id or flipped signature
    let voucher = crate::MintVoucher {
        token_id: 1234,
        price: 100,
        currency: currency.clone(),
        uri: String::from_str(&env, "ipfs://tampered-uri"),
        uri_hash: BytesN::from_array(&env, &[3u8; 32]),
        valid_until: 100000,
    };

    let invalid_signature = BytesN::from_array(&env, &[0xFFu8; 64]);
    let result = client.try_redeem(&buyer, &voucher, &invalid_signature);
    assert!(result.is_err());
}

fn creator_signing_key() -> SigningKey {
    let secret_key: ed25519_dalek::SecretKey = [7u8; 32];
    SigningKey::from_bytes(&secret_key)
}

fn sign_voucher(env: &Env, contract_id: &Address, voucher: &crate::MintVoucher) -> BytesN<64> {
    let signing_key = creator_signing_key();
    let digest = env.as_contract(contract_id, || LazyMint721::_voucher_digest(env, voucher));
    let mut msg = [0u8; 32];
    digest.copy_into_slice(&mut msg);
    let sig = signing_key.try_sign(&msg).unwrap();
    BytesN::<64>::from_array(env, &sig.to_bytes())
}

fn hash_uri(env: &Env, uri: &String) -> BytesN<32> {
    env.crypto().sha256(&uri.to_bytes()).into()
}

fn has_event_with_topic(events: &soroban_sdk::testutils::ContractEvents, symbol: &str) -> bool {
    use soroban_sdk::xdr::{ContractEventBody, ScVal};
    events.events().iter().any(|event| {
        let ContractEventBody::V0(body) = &event.body;
        body.topics.iter().any(|topic| {
            if let ScVal::Symbol(value) = topic {
                core::str::from_utf8(value.0.as_slice()).unwrap_or("") == symbol
            } else {
                false
            }
        })
    })
}

fn initialize_for_voucher_test(env: &Env, client: &LazyMint721Client<'_>, creator: &Address) {
    let signing_key = creator_signing_key();
    let pubkey = BytesN::from_array(env, &signing_key.verifying_key().to_bytes());
    client.initialize(
        creator,
        &pubkey,
        &String::from_str(env, "Test NFT"),
        &String::from_str(env, "TNFT"),
        &1000u64,
        &0u32,
        &Address::generate(env),
    );
}

#[test]
fn redeem_rejects_negative_price() {
    let (env, client, creator) = setup_test();
    initialize_for_voucher_test(&env, &client, &creator);
    let buyer = Address::generate(&env);
    let voucher = crate::MintVoucher {
        token_id: 1,
        price: -1,
        currency: Address::generate(&env),
        uri: String::from_str(&env, "ipfs://negative-price"),
        uri_hash: BytesN::from_array(&env, &[0; 32]),
        valid_until: 0,
    };

    assert_eq!(
        client.try_redeem(&buyer, &voucher, &BytesN::from_array(&env, &[0; 64])),
        Err(Ok(Error::InvalidPrice))
    );
}

#[test]
fn redeem_rejects_uri_that_does_not_match_signed_hash() {
    let (env, client, creator) = setup_test();
    initialize_for_voucher_test(&env, &client, &creator);
    let buyer = Address::generate(&env);
    let signed_uri = String::from_str(&env, "ipfs://signed-uri");
    let voucher = crate::MintVoucher {
        token_id: 1,
        price: 0,
        currency: Address::generate(&env),
        uri_hash: hash_uri(&env, &signed_uri),
        uri: String::from_str(&env, "ipfs://different-uri"),
        valid_until: 0,
    };
    let signature = sign_voucher(&env, &client.address, &voucher);

    assert_eq!(
        client.try_redeem(&buyer, &voucher, &signature),
        Err(Ok(Error::InvalidUriHash))
    );
}

#[test]
fn approval_events_and_burn_match_erc721_behavior() {
    let (env, client, creator) = setup_test();
    initialize_for_voucher_test(&env, &client, &creator);
    let buyer = Address::generate(&env);
    let uri = String::from_str(&env, "ipfs://burnable-token");
    let voucher = crate::MintVoucher {
        token_id: 1,
        price: 0,
        currency: Address::generate(&env),
        uri_hash: hash_uri(&env, &uri),
        uri,
        valid_until: 0,
    };
    let signature = sign_voucher(&env, &client.address, &voucher);
    let token_id = client.redeem(&buyer, &voucher, &signature);
    let approved = Address::generate(&env);

    client.approve(&buyer, &approved, &token_id);
    assert!(has_event_with_topic(&env.events().all(), "approve"));
    client.set_approval_for_all(&buyer, &approved, &true);
    assert!(has_event_with_topic(&env.events().all(), "appr_all"));

    client.burn(&buyer, &token_id);
    assert_eq!(
        client.try_owner_of(&token_id),
        Err(Ok(Error::TokenNotFound))
    );
    assert_eq!(client.balance_of(&buyer), 0);
    assert_eq!(client.total_supply(), 0);
}

#[test]
fn test_used_voucher_ttl_is_extended_on_redeem() {
    let (env, client, creator) = setup_test();
    let signing_key = creator_signing_key();
    let pubkey_bytes = signing_key.verifying_key().to_bytes();
    let pubkey = BytesN::from_array(&env, &pubkey_bytes);
    let royalty_receiver = Address::generate(&env);

    client.initialize(
        &creator,
        &pubkey,
        &String::from_str(&env, "Test NFT"),
        &String::from_str(&env, "TNFT"),
        &1000u64,
        &0u32,
        &royalty_receiver,
    );

    let buyer = Address::generate(&env);
    let currency = Address::generate(&env);
    let token_id = 42u64;
    let voucher = crate::MintVoucher {
        token_id,
        price: 0,
        currency,
        uri: String::from_str(&env, "ipfs://uri-42"),
        uri_hash: hash_uri(&env, &String::from_str(&env, "ipfs://uri-42")),
        valid_until: 0,
    };
    let sig = sign_voucher(&env, &client.address, &voucher);

    client.redeem(&buyer, &voucher, &sig);
    assert!(client.is_voucher_used(&token_id));

    // Jump ledger past default TTL threshold (50,000)
    env.ledger().with_mut(|li| {
        li.sequence_number += 60_000;
    });

    // Verify UsedVoucher persistent storage key did not expire
    assert!(client.is_voucher_used(&token_id));
}
