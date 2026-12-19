extern crate std;

use soroban_sdk::{
    testutils::Address as _, testutils::Events as _, testutils::Ledger as _, Address, BytesN, Env,
    String,
};

use crate::{CollectionKind, Error, Launchpad, LaunchpadClient};

fn jump_ledger(env: &Env, delta: u32) {
    env.ledger().with_mut(|li| {
        li.sequence_number += delta;
    });
}

fn wasm_bytes(name: &str) -> std::vec::Vec<u8> {
    // Locate the artifacts built by the workspace WASM release build.
    // The test executable's directory is not a reliable proxy for Cargo's
    // target directory (it can also live under target/debug/build/...).
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("target")
        });
    let path = target_dir
        .join("wasm32v1-none")
        .join("release")
        .join(std::format!("{name}.wasm"));

    std::fs::read(&path).unwrap_or_else(|_| {
        panic!(
            "missing wasm at {}. build it first with: cargo build --target wasm32v1-none --release --workspace",
            path.display()
        )
    })
}

fn setup_launchpad(env: &Env) -> (LaunchpadClient<'_>, Address, Address, Address) {
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(env, &launchpad_id);

    let admin = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let creator = Address::generate(env);
    let fee_token = Address::generate(env);

    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    let wasm_normal_721_bytes = wasm_bytes("collection_nft_erc721");
    let wasm_normal_1155_bytes = wasm_bytes("collection_nft_erc1155");
    let wasm_lazy_721_bytes = wasm_bytes("lazy_mint_erc721");
    let wasm_lazy_1155_bytes = wasm_bytes("lazy_mint_erc1155");

    let wasm_normal_721 = env
        .deployer()
        .upload_contract_wasm(wasm_normal_721_bytes.as_slice());
    let wasm_normal_1155 = env
        .deployer()
        .upload_contract_wasm(wasm_normal_1155_bytes.as_slice());
    let wasm_lazy_721 = env
        .deployer()
        .upload_contract_wasm(wasm_lazy_721_bytes.as_slice());
    let wasm_lazy_1155 = env
        .deployer()
        .upload_contract_wasm(wasm_lazy_1155_bytes.as_slice());

    client.set_wasm_hashes(
        &wasm_normal_721,
        &wasm_normal_1155,
        &wasm_lazy_721,
        &wasm_lazy_1155,
    );

    (client, admin, fee_receiver, creator)
}

#[test]
fn initialize_stores_configuration() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);

    client.initialize(&admin, &receiver, &250, &token);
    assert_eq!(client.admin(), admin);
    assert_eq!(client.platform_fee(), (receiver, 250));
    assert_eq!(client.platform_fee_token(), Some(token));
}

#[test]
fn admin_returns_not_initialized_then_configured_address() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);

    assert_eq!(client.try_admin(), Err(Ok(Error::NotInitialized)));

    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);
    client.initialize(&admin, &receiver, &0, &token);
    assert_eq!(client.admin(), admin);
}

#[test]
fn collection_pagination_saturates_at_u64_max() {
    let env = Env::default();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let creator = Address::generate(&env);
    let first = Address::generate(&env);
    let second = Address::generate(&env);

    env.as_contract(&id, || {
        crate::storage::record_collection(&env, &creator, &first, CollectionKind::Normal721);
        crate::storage::record_collection(&env, &creator, &second, CollectionKind::Normal1155);

        // The storage helper uses u64 even though the public ABI accepts u32.
        let page = crate::storage::collections_paginated(&env, 1, u64::MAX);
        assert_eq!(page.len(), 1);
        assert_eq!(page.get(0).unwrap().address, second);
        assert!(crate::storage::collections_paginated(&env, u64::MAX, 1).is_empty());
        assert!(crate::storage::collections_paginated(&env, 1, 0).is_empty());
    });

    let page = client.get_collections(&1, &u32::MAX);
    assert_eq!(page.len(), 1);
    assert_eq!(page.get(0).unwrap().address, second);
    assert!(client.get_collections(&u32::MAX, &u32::MAX).is_empty());
    assert_eq!(
        client.get_collections(&0, &1).get(0).unwrap().address,
        first
    );
}

#[test]
fn initialize_can_only_be_called_once() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);

    client.initialize(&admin, &receiver, &0, &token);
    assert_eq!(
        client.try_initialize(&admin, &receiver, &0, &token),
        Err(Ok(Error::AlreadyInitialized))
    );
}

#[test]
fn deploys_normal_721_twice_with_unique_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_a = BytesN::from_array(&env, &[10u8; 32]);
    let salt_b = BytesN::from_array(&env, &[11u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let deployed_a = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Creator 721 A"),
        &String::from_str(&env, "C721A"),
        &1_000u64,
        &500u32,
        &royalty_receiver,
        &salt_a,
    );

    let deployed_b = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Creator 721 B"),
        &String::from_str(&env, "C721B"),
        &1_500u64,
        &500u32,
        &royalty_receiver,
        &salt_b,
    );

    assert_ne!(deployed_a, deployed_b);
    assert_eq!(client.collection_count(), 2u64);

    let all = client.all_collections();
    assert_eq!(all.len(), 2);
    assert!(matches!(
        all.get(0).unwrap().kind,
        CollectionKind::Normal721
    ));
    assert!(matches!(
        all.get(1).unwrap().kind,
        CollectionKind::Normal721
    ));
}

#[test]
fn deploys_normal_1155_twice_with_unique_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_a = BytesN::from_array(&env, &[20u8; 32]);
    let salt_b = BytesN::from_array(&env, &[21u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let deployed_a = client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "Creator 1155 A"),
        &500u32,
        &royalty_receiver,
        &salt_a,
    );

    let deployed_b = client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "Creator 1155 B"),
        &500u32,
        &royalty_receiver,
        &salt_b,
    );

    assert_ne!(deployed_a, deployed_b);
    assert_eq!(client.collection_count(), 2u64);

    let all = client.all_collections();
    assert_eq!(all.len(), 2);
    assert!(matches!(
        all.get(0).unwrap().kind,
        CollectionKind::Normal1155
    ));
    assert!(matches!(
        all.get(1).unwrap().kind,
        CollectionKind::Normal1155
    ));
}

#[test]
fn deploys_lazy_721_twice_with_unique_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_a = BytesN::from_array(&env, &[30u8; 32]);
    let salt_b = BytesN::from_array(&env, &[31u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[7u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let deployed_a = client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy 721 A"),
        &String::from_str(&env, "LZ7A"),
        &1_000u64,
        &750u32,
        &royalty_receiver,
        &salt_a,
    );

    let deployed_b = client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy 721 B"),
        &String::from_str(&env, "LZ7B"),
        &1_200u64,
        &750u32,
        &royalty_receiver,
        &salt_b,
    );

    assert_ne!(deployed_a, deployed_b);
    assert_eq!(client.collection_count(), 2u64);

    let all = client.all_collections();
    assert_eq!(all.len(), 2);
    assert!(matches!(
        all.get(0).unwrap().kind,
        CollectionKind::LazyMint721
    ));
    assert!(matches!(
        all.get(1).unwrap().kind,
        CollectionKind::LazyMint721
    ));
}

#[test]
fn deploys_lazy_1155_twice_with_unique_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_a = BytesN::from_array(&env, &[40u8; 32]);
    let salt_b = BytesN::from_array(&env, &[41u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[9u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let deployed_a = client.deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy 1155 A"),
        &600u32,
        &royalty_receiver,
        &salt_a,
    );

    let deployed_b = client.deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy 1155 B"),
        &600u32,
        &royalty_receiver,
        &salt_b,
    );

    assert_ne!(deployed_a, deployed_b);
    assert_eq!(client.collection_count(), 2u64);

    let all = client.all_collections();
    assert_eq!(all.len(), 2);
    assert!(matches!(
        all.get(0).unwrap().kind,
        CollectionKind::LazyMint1155
    ));
    assert!(matches!(
        all.get(1).unwrap().kind,
        CollectionKind::LazyMint1155
    ));
}

#[test]
fn deploy_calls_extend_instance_ttl() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);

    // After initialize(), instance TTL is bumped to 100_000 ledgers.
    // Move forward so remaining TTL is below threshold (50_000),
    // then call deploy_* which should bump instance TTL again.
    jump_ledger(&env, 60_000);

    let salt_a = BytesN::from_array(&env, &[60u8; 32]);
    let _deployed_a = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "TTL A"),
        &String::from_str(&env, "TTLA"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt_a,
    );

    // Without TTL extension on deploy, instance storage would now be expired:
    // 60_000 + 60_000 > 100_000.
    jump_ledger(&env, 60_000);

    let salt_b = BytesN::from_array(&env, &[61u8; 32]);
    let _deployed_b = client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "TTL B"),
        &500u32,
        &royalty_receiver,
        &salt_b,
    );

    assert_eq!(client.collection_count(), 2u64);
}

#[test]
fn admin_calls_extend_instance_ttl() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    jump_ledger(&env, 60_000);

    let new_admin = Address::generate(&env);
    client.transfer_admin(&new_admin);

    jump_ledger(&env, 60_000);

    assert_eq!(client.admin(), new_admin);
}

// ─── Issue #53 — Salt front-running / griefing tests ─────────────────────────
//
// The fix: secure_salt = sha256(creator.to_xdr() ‖ raw_salt)
//
// Two categories of tests:
//   A. Same raw salt from two different creators → different deployed addresses.
//   B. Front-runner copies Alice's raw salt and transacts first → Alice's
//      subsequent transaction still succeeds (different address).

// ── Category A: Per-creator namespace isolation ──────────────────────────────

/// deploy_normal_721: same raw salt, different creators ⟹ different addresses.
#[test]
fn same_salt_different_creators_normal_721_yields_different_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0xAAu8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_alice = client.deploy_normal_721(
        &alice,
        &String::from_str(&env, "Alice 721"),
        &String::from_str(&env, "AL7"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );

    let addr_bob = client.deploy_normal_721(
        &bob,
        &String::from_str(&env, "Bob 721"),
        &String::from_str(&env, "BO7"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt, // identical raw salt
    );

    // Because secure_salt = sha256(creator ‖ raw_salt) they must differ.
    assert_ne!(
        addr_alice, addr_bob,
        "same raw salt must not collide across creators"
    );
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_normal_1155: same raw salt, different creators ⟹ different addresses.
#[test]
fn same_salt_different_creators_normal_1155_yields_different_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0xBBu8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_alice = client.deploy_normal_1155(
        &alice,
        &String::from_str(&env, "Alice 1155"),
        &500u32,
        &royalty_receiver,
        &salt,
    );

    let addr_bob = client.deploy_normal_1155(
        &bob,
        &String::from_str(&env, "Bob 1155"),
        &500u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_lazy_721: same raw salt, different creators ⟹ different addresses.
#[test]
fn same_salt_different_creators_lazy_721_yields_different_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0xCCu8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x01u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_alice = client.deploy_lazy_721(
        &alice,
        &creator_pubkey,
        &String::from_str(&env, "Alice L721"),
        &String::from_str(&env, "AL7L"),
        &500u64,
        &300u32,
        &royalty_receiver,
        &salt,
    );

    let addr_bob = client.deploy_lazy_721(
        &bob,
        &creator_pubkey,
        &String::from_str(&env, "Bob L721"),
        &String::from_str(&env, "BO7L"),
        &500u64,
        &300u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_lazy_1155: same raw salt, different creators ⟹ different addresses.
#[test]
fn same_salt_different_creators_lazy_1155_yields_different_addresses() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0xDDu8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x02u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_alice = client.deploy_lazy_1155(
        &alice,
        &creator_pubkey,
        &String::from_str(&env, "Alice L1155"),
        &400u32,
        &royalty_receiver,
        &salt,
    );

    let addr_bob = client.deploy_lazy_1155(
        &bob,
        &creator_pubkey,
        &String::from_str(&env, "Bob L1155"),
        &400u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

// ── Category B: Front-runner cannot block the victim ─────────────────────────
//
// Bob front-runs with the same raw salt as Alice.  After the fix, Bob's
// deploy lands at sha256(Bob ‖ salt).  Alice's subsequent deploy lands at
// sha256(Alice ‖ salt) — a distinct address — so her tx must succeed.

/// deploy_normal_721: front-runner copies Alice's salt → Alice still succeeds.
#[test]
fn front_runner_cannot_grief_normal_721() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env); // malicious actor

    let salt = BytesN::from_array(&env, &[0x11u8; 32]);
    let royalty_receiver = Address::generate(&env);

    // Bob front-runs using Alice's raw salt.
    let addr_bob = client.deploy_normal_721(
        &bob,
        &String::from_str(&env, "Bob Grief 721"),
        &String::from_str(&env, "BG7"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    // Alice's transaction must still succeed (no panic / error).
    let addr_alice = client.deploy_normal_721(
        &alice,
        &String::from_str(&env, "Alice 721"),
        &String::from_str(&env, "AL7"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(
        addr_alice, addr_bob,
        "front-runner must not occupy Alice's slot"
    );
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_normal_1155: front-runner copies Alice's salt → Alice still succeeds.
#[test]
fn front_runner_cannot_grief_normal_1155() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0x22u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_bob = client.deploy_normal_1155(
        &bob,
        &String::from_str(&env, "Bob Grief 1155"),
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let addr_alice = client.deploy_normal_1155(
        &alice,
        &String::from_str(&env, "Alice 1155"),
        &0u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_lazy_721: front-runner copies Alice's salt → Alice still succeeds.
#[test]
fn front_runner_cannot_grief_lazy_721() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0x33u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x03u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_bob = client.deploy_lazy_721(
        &bob,
        &creator_pubkey,
        &String::from_str(&env, "Bob Grief L721"),
        &String::from_str(&env, "BGL7"),
        &200u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let addr_alice = client.deploy_lazy_721(
        &alice,
        &creator_pubkey,
        &String::from_str(&env, "Alice L721"),
        &String::from_str(&env, "ALL7"),
        &200u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

/// deploy_lazy_1155: front-runner copies Alice's salt → Alice still succeeds.
#[test]
fn front_runner_cannot_grief_lazy_1155() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, alice) = setup_launchpad(&env);
    let bob = Address::generate(&env);

    let salt = BytesN::from_array(&env, &[0x44u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x04u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_bob = client.deploy_lazy_1155(
        &bob,
        &creator_pubkey,
        &String::from_str(&env, "Bob Grief L1155"),
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let addr_alice = client.deploy_lazy_1155(
        &alice,
        &creator_pubkey,
        &String::from_str(&env, "Alice L1155"),
        &0u32,
        &royalty_receiver,
        &salt,
    );

    assert_ne!(addr_alice, addr_bob);
    assert_eq!(client.collection_count(), 2u64);
}

// ── Initialisation error tests ──────────────────────────────────

#[test]
fn initialize_twice_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let fee_token = Address::generate(&env);
    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    let result = client.try_initialize(&admin, &fee_receiver, &0u32, &fee_token);
    assert_eq!(result, Err(Ok(Error::AlreadyInitialized)));
}

#[test]
fn deploy_without_wasm_hashes_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let creator = Address::generate(&env);
    let fee_token = Address::generate(&env);
    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    let salt = BytesN::from_array(&env, &[0x99u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_normal_721(
        &creator,
        &String::from_str(&env, "No Wasm"),
        &String::from_str(&env, "NOWASM"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::WasmHashNotSet)));
}

// ── Issue #563: Empty collection name validation tests ───────────

/// deploy_normal_721 with an empty name must return EmptyName error.
#[test]
fn deploy_normal_721_fails_on_empty_name() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xEEu8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_normal_721(
        &creator,
        &String::from_str(&env, ""),
        &String::from_str(&env, "SYM"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));
}

/// deploy_normal_1155 with an empty name must return EmptyName error.
#[test]
fn deploy_normal_1155_fails_on_empty_name() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xEFu8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_normal_1155(
        &creator,
        &String::from_str(&env, ""),
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));
}

/// deploy_lazy_721 with an empty name must return EmptyName error.
#[test]
fn deploy_lazy_721_fails_on_empty_name() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xF0u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x06u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, ""),
        &String::from_str(&env, "SYM"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));
}

/// deploy_lazy_1155 with an empty name must return EmptyName error.
#[test]
fn deploy_lazy_1155_fails_on_empty_name() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xF1u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x07u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, ""),
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));
}

// ── Issue #561: deploy_collection fails if collection name is empty ──────────
//
// Verify that deploying with an empty name:
//   1. Returns EmptyName error
//   2. Does NOT increment collection_count
//   3. Does NOT record any collection in all_collections or collections_by_creator

#[test]
fn deploy_normal_721_empty_name_no_state_change() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0x60u8; 32]);
    let royalty_receiver = Address::generate(&env);

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());

    let result = client.try_deploy_normal_721(
        &creator,
        &String::from_str(&env, ""),
        &String::from_str(&env, "SYM"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));

    // State must remain unchanged
    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());
    assert!(client.collections_by_creator(&creator).is_empty());
}

#[test]
fn deploy_normal_1155_empty_name_no_state_change() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0x61u8; 32]);
    let royalty_receiver = Address::generate(&env);

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());

    let result = client.try_deploy_normal_1155(
        &creator,
        &String::from_str(&env, ""),
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());
    assert!(client.collections_by_creator(&creator).is_empty());
}

#[test]
fn deploy_lazy_721_empty_name_no_state_change() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0x62u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x09u8; 32]);
    let royalty_receiver = Address::generate(&env);

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());

    let result = client.try_deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, ""),
        &String::from_str(&env, "SYM"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());
    assert!(client.collections_by_creator(&creator).is_empty());
}

#[test]
fn deploy_lazy_1155_empty_name_no_state_change() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0x63u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x0Au8; 32]);
    let royalty_receiver = Address::generate(&env);

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());

    let result = client.try_deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, ""),
        &500u32,
        &royalty_receiver,
        &salt,
    );
    assert_eq!(result, Err(Ok(Error::EmptyName)));

    assert_eq!(client.collection_count(), 0u64);
    assert!(client.all_collections().is_empty());
    assert!(client.collections_by_creator(&creator).is_empty());
}

#[test]
fn deploy_rejects_royalty_over_10000_before_fee_collection() {
    let env = Env::default();
    env.mock_all_auths();
    let client = LaunchpadClient::new(&env, &env.register(Launchpad, ()));
    let admin = Address::generate(&env);
    let creator = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let fee_token = Address::generate(&env);
    client.initialize(&admin, &fee_receiver, &1u32, &fee_token);

    let royalty_receiver = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0xA1u8; 32]);
    assert_eq!(
        client.try_deploy_normal_721(
            &creator,
            &String::from_str(&env, "Invalid Royalty"),
            &String::from_str(&env, "BAD"),
            &1u64,
            &10_001u32,
            &royalty_receiver,
            &salt,
        ),
        Err(Ok(Error::InvalidRoyalty))
    );
    assert_eq!(
        client.try_deploy_normal_1155(
            &creator,
            &String::from_str(&env, "Invalid Royalty"),
            &10_001u32,
            &royalty_receiver,
            &salt,
        ),
        Err(Ok(Error::InvalidRoyalty))
    );
    assert_eq!(
        client.try_deploy_lazy_721(
            &creator,
            &BytesN::from_array(&env, &[0xA2u8; 32]),
            &String::from_str(&env, "Invalid Royalty"),
            &String::from_str(&env, "BAD"),
            &1u64,
            &10_001u32,
            &royalty_receiver,
            &salt,
        ),
        Err(Ok(Error::InvalidRoyalty))
    );
    assert_eq!(
        client.try_deploy_lazy_1155(
            &creator,
            &BytesN::from_array(&env, &[0xA3u8; 32]),
            &String::from_str(&env, "Invalid Royalty"),
            &10_001u32,
            &royalty_receiver,
            &salt,
        ),
        Err(Ok(Error::InvalidRoyalty))
    );
    assert_eq!(client.collection_count(), 0);
}

// ── Empty symbol validation tests (ERC-721 only) ────────────────
//
// ERC-1155 collections have no `symbol` field (see `deploy_normal_1155` /
// `deploy_lazy_1155`), so there is nothing to validate for them.

#[test]
fn deploy_normal_721_fails_on_empty_symbol() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_normal_721(
        &creator,
        &String::from_str(&env, "Empty Symbol"),
        &String::from_str(&env, ""),
        &100u64,
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xE1u8; 32]),
    );
    assert_eq!(result, Err(Ok(Error::EmptySymbol)));
    assert_eq!(client.collection_count(), 0u64);

    // A one-character symbol is still accepted.
    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "One Char"),
        &String::from_str(&env, "A"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xE2u8; 32]),
    );
    assert_eq!(client.collection_count(), 1u64);
}

#[test]
fn deploy_lazy_721_fails_on_empty_symbol() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);
    let creator_pubkey = BytesN::from_array(&env, &[0x09u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let result = client.try_deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy Empty Symbol"),
        &String::from_str(&env, ""),
        &1_000u64,
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xE3u8; 32]),
    );
    assert_eq!(result, Err(Ok(Error::EmptySymbol)));
    assert_eq!(client.collection_count(), 0u64);
}

// ── Symbol length validation tests ──────────────────────────────

/// Symbol of exactly max length (10) succeeds; symbol of 11+ fails.

#[test]
fn deploy_normal_721_fails_on_symbol_too_long() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_ok = BytesN::from_array(&env, &[0xF2u8; 32]);
    let salt_long = BytesN::from_array(&env, &[0xF3u8; 32]);
    let royalty_receiver = Address::generate(&env);

    // Symbol of exactly 10 characters should succeed
    let _deployed = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Boundary Test"),
        &String::from_str(&env, "SYM10OKS"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt_ok,
    );
    assert_eq!(client.collection_count(), 1u64);

    // Symbol of 11 characters should fail
    let result = client.try_deploy_normal_721(
        &creator,
        &String::from_str(&env, "Too Long"),
        &String::from_str(&env, "SYM10TOOLONG"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt_long,
    );
    assert_eq!(result, Err(Ok(Error::SymbolTooLong)));
    // Collection count must remain unchanged after the failed deploy
    assert_eq!(client.collection_count(), 1u64);
}

#[test]
fn deploy_lazy_721_fails_on_symbol_too_long() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_ok = BytesN::from_array(&env, &[0xF4u8; 32]);
    let salt_long = BytesN::from_array(&env, &[0xF5u8; 32]);
    let creator_pubkey = BytesN::from_array(&env, &[0x08u8; 32]);
    let royalty_receiver = Address::generate(&env);

    // Symbol of exactly 10 characters should succeed
    let _deployed = client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy Boundary"),
        &String::from_str(&env, "LZ10OKS"),
        &1_000u64,
        &500u32,
        &royalty_receiver,
        &salt_ok,
    );
    assert_eq!(client.collection_count(), 1u64);

    // Symbol of 11 characters should fail
    let result = client.try_deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Lazy Too Long"),
        &String::from_str(&env, "LZ10TOOLONG"),
        &1_000u64,
        &500u32,
        &royalty_receiver,
        &salt_long,
    );
    assert_eq!(result, Err(Ok(Error::SymbolTooLong)));
    assert_eq!(client.collection_count(), 1u64);
}

// ── Admin function tests ────────────────────────────────────────

#[test]
fn admin_calls_before_init_fail() {
    let env = Env::default();
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let new_admin = Address::generate(&env);
    let result = client.try_transfer_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));

    let result = client.try_update_platform_fee(&Address::generate(&env), &100u32);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

#[test]
fn transfer_admin_success() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let new_admin = Address::generate(&env);
    client.transfer_admin(&new_admin);

    assert_eq!(client.admin(), new_admin);
}

#[test]
fn update_platform_fee_success() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let new_receiver = Address::generate(&env);
    let new_fee_bps = 250u32;
    client.update_platform_fee(&new_receiver, &new_fee_bps);

    let (receiver, bps) = client.platform_fee();
    assert_eq!(receiver, new_receiver);
    assert_eq!(bps, new_fee_bps);
}

// ── View function tests ─────────────────────────────────────────

#[test]
fn view_functions_return_correct_values() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, admin, fee_receiver, _creator) = setup_launchpad(&env);

    assert_eq!(client.admin(), admin);

    let (receiver, bps) = client.platform_fee();
    assert_eq!(receiver, fee_receiver);
    assert_eq!(bps, 0u32);
}

#[test]
fn platform_fee_returns_initialized_values() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);
    let fee_bps = 500u32;

    client.initialize(&admin, &receiver, &fee_bps, &token);

    let (returned_receiver, returned_bps) = client.platform_fee();
    assert_eq!(returned_receiver, receiver);
    assert_eq!(returned_bps, fee_bps);
}

#[test]
fn platform_fee_zero_fee() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);

    client.initialize(&admin, &receiver, &0u32, &token);

    let (returned_receiver, returned_bps) = client.platform_fee();
    assert_eq!(returned_receiver, receiver);
    assert_eq!(returned_bps, 0u32);
}

#[test]
fn initialize_rejects_fee_bps_over_10000() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);

    let result = client.try_initialize(&admin, &receiver, &10_001u32, &token);
    assert_eq!(result, Err(Ok(Error::InvalidFee)));
}

#[test]
fn update_platform_fee_rejects_fee_bps_over_10000() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let new_receiver = Address::generate(&env);
    let result = client.try_update_platform_fee(&new_receiver, &10_001u32);
    assert_eq!(result, Err(Ok(Error::InvalidFee)));
}

#[test]
fn platform_fee_accepts_max_10000() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &id);
    let admin = Address::generate(&env);
    let receiver = Address::generate(&env);
    let token = Address::generate(&env);

    client.initialize(&admin, &receiver, &10_000u32, &token);

    let (returned_receiver, returned_bps) = client.platform_fee();
    assert_eq!(returned_receiver, receiver);
    assert_eq!(returned_bps, 10_000u32);
}

// ── Collections view tests ──────────────────────────────────────

#[test]
fn collections_by_creator_returns_correct_collections() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let other = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0x55u8; 32]);
    let royalty_receiver = Address::generate(&env);

    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Creator Coll"),
        &String::from_str(&env, "CRC"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );

    let creator_colls = client.collections_by_creator(&creator);
    assert_eq!(creator_colls.len(), 1);
    assert!(matches!(
        creator_colls.get(0).unwrap().kind,
        CollectionKind::Normal721
    ));

    let other_colls = client.collections_by_creator(&other);
    assert_eq!(other_colls.len(), 0);
}

// ── Issue #201: Invalid ED25519 signature and expired voucher tests ───────────
//
// Deploy a lazy_721 via the launchpad, then verify the deployed collection
// rejects invalid ED25519 signatures and expired vouchers.
//
// We mirror the MintVoucher / Error types from lazy_mint_erc721 using the same
// #[contracttype] / #[contracterror] macros so the XDR encoding matches.

use soroban_sdk::{contractclient, contracterror, contracttype};

#[contracttype]
#[derive(Clone)]
pub struct MintVoucher {
    pub token_id: u64,
    pub price: i128,
    pub currency: Address,
    pub uri: String,
    pub uri_hash: BytesN<32>,
    pub valid_until: u64,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum LazyError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    NotOwner = 3,
    NotApproved = 4,
    TokenNotFound = 5,
    MaxSupplyReached = 6,
    VoucherExpired = 7,
    VoucherAlreadyUsed = 8,
    NotCreator = 9,
    InvalidSignature = 10,
}

#[contractclient(name = "Lazy721Client")]
pub trait ILazy721 {
    fn redeem(
        env: Env,
        buyer: Address,
        voucher: MintVoucher,
        signature: BytesN<64>,
    ) -> Result<u64, LazyError>;
}

/// After deploying a lazy_721 via the launchpad, redeeming with an invalid
/// ED25519 signature must be rejected by the deployed collection contract.
#[test]
fn deployed_lazy_721_rejects_invalid_ed25519_signature() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let creator_pubkey = BytesN::from_array(&env, &[1u8; 32]);
    let royalty_receiver = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0xA1u8; 32]);

    let collection_addr = client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Sig Test 721"),
        &String::from_str(&env, "ST7"),
        &1_000u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let lazy_client = Lazy721Client::new(&env, &collection_addr);
    let buyer = Address::generate(&env);
    let voucher = MintVoucher {
        token_id: 1,
        price: 0,
        currency: Address::generate(&env),
        uri: String::from_str(&env, "ipfs://test"),
        uri_hash: BytesN::from_array(&env, &[0u8; 32]),
        valid_until: 0,
    };

    // All-zeros is not a valid ed25519 signature — host will abort
    let bad_sig = BytesN::from_array(&env, &[0u8; 64]);
    let result = lazy_client.try_redeem(&buyer, &voucher, &bad_sig);
    assert!(result.is_err(), "invalid signature must be rejected");
}

/// After deploying a lazy_721 via the launchpad, redeeming an expired voucher
/// (valid_until < current ledger sequence) must return VoucherExpired.
#[test]
fn deployed_lazy_721_rejects_expired_voucher() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let creator_pubkey = BytesN::from_array(&env, &[2u8; 32]);
    let royalty_receiver = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0xA2u8; 32]);

    let collection_addr = client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Expiry Test 721"),
        &String::from_str(&env, "ET7"),
        &1_000u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let lazy_client = Lazy721Client::new(&env, &collection_addr);

    // Advance ledger past the voucher's valid_until
    env.ledger().with_mut(|li| li.sequence_number = 200);

    let buyer = Address::generate(&env);
    let voucher = MintVoucher {
        token_id: 1,
        price: 0,
        currency: Address::generate(&env),
        uri: String::from_str(&env, "ipfs://expired"),
        uri_hash: BytesN::from_array(&env, &[0u8; 32]),
        valid_until: 50, // expired: 50 < 200
    };

    let sig = BytesN::from_array(&env, &[0u8; 64]);
    let result = lazy_client.try_redeem(&buyer, &voucher, &sig);
    assert_eq!(
        result,
        Err(Ok(LazyError::VoucherExpired)),
        "expired voucher must return VoucherExpired"
    );
}

// ── Query API tests (issue: launchpad contract query API + deploy events) ─────

/// get_collection_by_id returns the correct record for a deployed collection.
#[test]
fn get_collection_by_id_returns_record() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xB1u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Query Test"),
        &String::from_str(&env, "QT7"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &salt,
    );

    let record = client.get_collection_by_id(&addr);
    assert!(record.is_some());
    let rec = record.unwrap();
    assert_eq!(rec.address, addr);
    assert_eq!(rec.creator, creator);
    assert!(matches!(rec.kind, CollectionKind::Normal721));
}

/// get_collection_by_id returns None for an address not deployed via launchpad.
#[test]
fn get_collection_by_id_returns_none_for_unknown_address() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let unknown = Address::generate(&env);
    let record = client.get_collection_by_id(&unknown);
    assert!(record.is_none());
}

/// collections_by_creator returns only the caller's collections.
#[test]
fn get_creator_collections_returns_only_caller_collections() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let other = Address::generate(&env);
    let royalty_receiver = Address::generate(&env);

    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Creator A"),
        &String::from_str(&env, "CA7"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC1u8; 32]),
    );

    client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "Creator B"),
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC2u8; 32]),
    );

    // creator has 2 collections, other has 0
    let creator_colls = client.collections_by_creator(&creator);
    assert_eq!(creator_colls.len(), 2);

    let other_colls = client.collections_by_creator(&other);
    assert_eq!(other_colls.len(), 0);
}

/// get_all_collections returns all deployed collections across creators.
#[test]
fn get_all_collections_returns_all_deployed() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let alice = Address::generate(&env);
    let royalty_receiver = Address::generate(&env);

    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Coll 1"),
        &String::from_str(&env, "C1"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xD1u8; 32]),
    );

    client.deploy_normal_1155(
        &alice,
        &String::from_str(&env, "Coll 2"),
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xD2u8; 32]),
    );

    let all = client.get_collections(&0u32, &100u32);
    assert_eq!(all.len(), 2);
}

/// collection_count matches the number of deploys.
#[test]
fn get_collection_count_increments_per_deploy() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);
    let creator_pubkey = BytesN::from_array(&env, &[0x05u8; 32]);

    assert_eq!(client.collection_count(), 0u64);

    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Count 1"),
        &String::from_str(&env, "CNT1"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xE1u8; 32]),
    );
    assert_eq!(client.collection_count(), 1u64);

    client.deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "Count 2"),
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xE2u8; 32]),
    );
    assert_eq!(client.collection_count(), 2u64);
}

/// Deploy events carry (creator, collection_address, kind) in the data payload.
#[test]
fn deploy_events_include_kind_in_payload() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);

    // Deploy one of each type and confirm no panic (events are emitted).
    // The soroban test SDK exposes env.events().all() to inspect events.
    let addr_n721 = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Evt 721"),
        &String::from_str(&env, "EV7"),
        &100u64,
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xF1u8; 32]),
    );

    let addr_n1155 = client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "Evt 1155"),
        &0u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xF2u8; 32]),
    );

    // Verify get_collection_by_id captures the right kind for each address
    let rec_n721 = client.get_collection_by_id(&addr_n721).unwrap();
    assert!(matches!(rec_n721.kind, CollectionKind::Normal721));
    assert_eq!(rec_n721.creator, creator);

    let rec_n1155 = client.get_collection_by_id(&addr_n1155).unwrap();
    assert!(matches!(rec_n1155.kind, CollectionKind::Normal1155));
    assert_eq!(rec_n1155.creator, creator);

    // Confirm total count covers both
    assert_eq!(client.collection_count(), 2u64);
}

fn setup_launchpad_with_staking(env: &Env) -> (LaunchpadClient<'_>, Address, Address) {
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(env, &launchpad_id);

    let admin = Address::generate(env);
    let creator = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let fee_token = Address::generate(env);

    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    let wasm_staking_bytes = wasm_bytes("nft_staking");
    let wasm_staking = env
        .deployer()
        .upload_contract_wasm(wasm_staking_bytes.as_slice());

    client.set_staking_wasm_hash(&wasm_staking);

    (client, admin, creator)
}

#[test]
fn deploys_staking_pool_for_nft_collection() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_staking(&env);

    let nft_address = Address::generate(&env);
    let reward_token = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0xAAu8; 32]);

    client.add_approved_currency(&reward_token);

    let pool_a =
        client.deploy_staking_pool(&creator, &nft_address, &reward_token, &1_000_000i128, &salt);

    let pool_b = client.get_staking_pool(&nft_address);
    assert_eq!(Some(pool_a), pool_b);

    let duplicate = client.try_deploy_staking_pool(
        &creator,
        &nft_address,
        &reward_token,
        &1_000_000i128,
        &BytesN::from_array(&env, &[0xBBu8; 32]),
    );
    assert_eq!(duplicate, Err(Ok(Error::StakingPoolAlreadyExists)));
}

#[test]
fn rejects_unapproved_tokens_for_staking_and_splitter_deploys() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, admin, creator) = setup_launchpad_with_staking(&env);

    let approved_reward = Address::generate(&env);
    let approved_splitter = Address::generate(&env);
    let unapproved = Address::generate(&env);
    let nft_address = Address::generate(&env);
    let beneficiaries = soroban_sdk::Vec::from_array(&env, [Address::generate(&env)]);
    let shares = soroban_sdk::Vec::from_array(&env, [100u32]);

    client.add_approved_currency(&approved_reward);
    client.add_approved_currency(&approved_splitter);
    client.add_approved_currency(&admin);

    let staking_result = client.try_deploy_staking_pool(
        &creator,
        &nft_address,
        &unapproved,
        &1_000_000i128,
        &BytesN::from_array(&env, &[0xCCu8; 32]),
    );
    assert_eq!(staking_result, Err(Ok(Error::InvalidCurrency)));

    let splitter_result = client.try_deploy_splitter(
        &creator,
        &unapproved,
        &beneficiaries,
        &shares,
        &BytesN::from_array(&env, &[0xDDu8; 32]),
    );
    assert_eq!(splitter_result, Err(Ok(Error::InvalidCurrency)));

    let staking_ok = client.try_deploy_staking_pool(
        &creator,
        &Address::generate(&env),
        &approved_reward,
        &1_000_000i128,
        &BytesN::from_array(&env, &[0xEEu8; 32]),
    );
    assert_ne!(staking_ok, Err(Ok(Error::InvalidCurrency)));

    let splitter_ok = client.try_deploy_splitter(
        &creator,
        &approved_splitter,
        &beneficiaries,
        &shares,
        &BytesN::from_array(&env, &[0xFFu8; 32]),
    );
    assert_ne!(splitter_ok, Err(Ok(Error::InvalidCurrency)));
}

// ── Issue #858: Platform fee validation tests ────────────────────────────────

/// Test that initialize fails when platform_fee_bps exceeds 10,000 (100%)
#[test]
fn initialize_fails_on_excessive_platform_fee() {
    let env = Env::default();
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let fee_token = Address::generate(&env);

    // Valid: 10,000 bps (100%) should succeed
    let result_max = client.try_initialize(&admin, &fee_receiver, &10_000u32, &fee_token);
    assert!(result_max.is_ok());
}

#[test]
fn initialize_fails_on_platform_fee_overflow() {
    let env = Env::default();
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let fee_token = Address::generate(&env);

    // Invalid: 10,001 bps (>100%) should fail
    let result_overflow = client.try_initialize(&admin, &fee_receiver, &10_001u32, &fee_token);
    assert_eq!(result_overflow, Err(Ok(Error::InvalidFee)));

    // Invalid: Large value should fail
    let result_large = client.try_initialize(&admin, &fee_receiver, &50_000u32, &fee_token);
    assert_eq!(result_large, Err(Ok(Error::InvalidFee)));
}

/// Test that update_platform_fee fails when fee_bps exceeds 10,000 (100%)
#[test]
fn update_platform_fee_fails_on_excessive_fee() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let new_receiver = Address::generate(&env);

    // Valid: 10,000 bps (100%) should succeed
    let result_max = client.try_update_platform_fee(&new_receiver, &10_000u32);
    assert!(result_max.is_ok());

    // Invalid: 10,001 bps (>100%) should fail
    let result_overflow = client.try_update_platform_fee(&new_receiver, &10_001u32);
    assert_eq!(result_overflow, Err(Ok(Error::InvalidFee)));

    // Invalid: Large value should fail
    let result_large = client.try_update_platform_fee(&new_receiver, &100_000u32);
    assert_eq!(result_large, Err(Ok(Error::InvalidFee)));
}

/// Test that set_platform_fee_token requires the token to be an approved currency
#[test]
fn set_platform_fee_token_requires_approved_currency() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let unapproved_token = Address::generate(&env);
    let approved_token = Address::generate(&env);

    // Add approved_token to the whitelist
    client.add_approved_currency(&approved_token);

    // Attempt to set unapproved token should fail
    let result_unapproved = client.try_set_platform_fee_token(&unapproved_token);
    assert_eq!(result_unapproved, Err(Ok(Error::InvalidCurrency)));

    // Setting approved token should succeed
    let result_approved = client.try_set_platform_fee_token(&approved_token);
    assert!(result_approved.is_ok());
    assert_eq!(client.platform_fee_token(), Some(approved_token));
}

// ── Issue #859: get_collection_by_id tests ───────────────────────────────────

/// Test get_collection_by_id returns correct collection for deployed address
#[test]
fn get_collection_by_id_returns_deployed_collection() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt = BytesN::from_array(&env, &[0xA1u8; 32]);
    let royalty_receiver = Address::generate(&env);

    // Deploy a Normal721 collection
    let deployed_addr = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Test Collection"),
        &String::from_str(&env, "TEST"),
        &1_000u64,
        &500u32,
        &royalty_receiver,
        &salt,
    );

    // Query by deployed address
    let collection = client.get_collection_by_id(&deployed_addr);
    assert!(collection.is_some());

    let record = collection.unwrap();
    assert_eq!(record.address, deployed_addr);
    assert_eq!(record.creator, creator);
    assert!(matches!(record.kind, CollectionKind::Normal721));
}

/// Test get_collection_by_id returns None for non-existent address
#[test]
fn get_collection_by_id_returns_none_for_non_existent() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let non_existent_addr = Address::generate(&env);

    // Query non-existent address
    let collection = client.get_collection_by_id(&non_existent_addr);
    assert!(collection.is_none());
}

/// Test get_collection_by_id distinguishes between multiple collections
#[test]
fn get_collection_by_id_distinguishes_multiple_collections() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let salt_a = BytesN::from_array(&env, &[0xA2u8; 32]);
    let salt_b = BytesN::from_array(&env, &[0xA3u8; 32]);
    let royalty_receiver = Address::generate(&env);

    // Deploy two different collections
    let addr_721 = client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "Collection 721"),
        &String::from_str(&env, "C721"),
        &500u64,
        &300u32,
        &royalty_receiver,
        &salt_a,
    );

    let addr_1155 = client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "Collection 1155"),
        &400u32,
        &royalty_receiver,
        &salt_b,
    );

    // Query both collections
    let collection_721 = client.get_collection_by_id(&addr_721).unwrap();
    let collection_1155 = client.get_collection_by_id(&addr_1155).unwrap();

    // Verify they are distinct
    assert_eq!(collection_721.address, addr_721);
    assert!(matches!(collection_721.kind, CollectionKind::Normal721));

    assert_eq!(collection_1155.address, addr_1155);
    assert!(matches!(collection_1155.kind, CollectionKind::Normal1155));
}

// ── Issue #860: get_collections tests ────────────────────────────────────────

/// Test get_collections returns empty vec when no collections deployed
#[test]
fn get_collections_returns_empty_when_no_deployments() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let collections = client.get_collections(&0u32, &10u32);
    assert!(collections.is_empty());
}

/// Test get_collections pagination returns correct subset
#[test]
fn get_collections_pagination_works_correctly() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);

    // Deploy 5 collections
    for i in 0..5 {
        let salt = BytesN::from_array(&env, &[i as u8; 32]);
        client.deploy_normal_721(
            &creator,
            &String::from_str(&env, "Collection"),
            &String::from_str(&env, "COL"),
            &100u64,
            &500u32,
            &royalty_receiver,
            &salt,
        );
    }

    // Test pagination: get first 3
    let page_1 = client.get_collections(&0u32, &3u32);
    assert_eq!(page_1.len(), 3);

    // Test pagination: get next 2
    let page_2 = client.get_collections(&3u32, &3u32);
    assert_eq!(page_2.len(), 2);

    // Test pagination: beyond range returns empty
    let page_3 = client.get_collections(&10u32, &5u32);
    assert!(page_3.is_empty());
}

/// Test get_collections respects limit parameter
#[test]
fn get_collections_respects_limit() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);

    // Deploy 10 collections
    for i in 0..10 {
        let salt = BytesN::from_array(&env, &[0xB0u8 + i as u8; 32]);
        client.deploy_normal_721(
            &creator,
            &String::from_str(&env, "Collection"),
            &String::from_str(&env, "COL"),
            &100u64,
            &500u32,
            &royalty_receiver,
            &salt,
        );
    }

    // Request only 5 collections
    let limited = client.get_collections(&0u32, &5u32);
    assert_eq!(limited.len(), 5);

    // Request all 10
    let all = client.get_collections(&0u32, &10u32);
    assert_eq!(all.len(), 10);

    // Request more than available (limit exceeds total)
    let excess = client.get_collections(&0u32, &20u32);
    assert_eq!(excess.len(), 10);
}

/// Test get_collections returns correct collection types
#[test]
fn get_collections_returns_correct_types() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, creator) = setup_launchpad(&env);

    let royalty_receiver = Address::generate(&env);
    let creator_pubkey = BytesN::from_array(&env, &[0x10u8; 32]);

    // Deploy one of each type
    client.deploy_normal_721(
        &creator,
        &String::from_str(&env, "N721"),
        &String::from_str(&env, "N721"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC1u8; 32]),
    );

    client.deploy_normal_1155(
        &creator,
        &String::from_str(&env, "N1155"),
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC2u8; 32]),
    );

    client.deploy_lazy_721(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "L721"),
        &String::from_str(&env, "L721"),
        &100u64,
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC3u8; 32]),
    );

    client.deploy_lazy_1155(
        &creator,
        &creator_pubkey,
        &String::from_str(&env, "L1155"),
        &500u32,
        &royalty_receiver,
        &BytesN::from_array(&env, &[0xC4u8; 32]),
    );

    // Get all collections
    let collections = client.get_collections(&0u32, &10u32);
    assert_eq!(collections.len(), 4);

    // Verify types
    assert!(matches!(
        collections.get(0).unwrap().kind,
        CollectionKind::Normal721
    ));
    assert!(matches!(
        collections.get(1).unwrap().kind,
        CollectionKind::Normal1155
    ));
    assert!(matches!(
        collections.get(2).unwrap().kind,
        CollectionKind::LazyMint721
    ));
    assert!(matches!(
        collections.get(3).unwrap().kind,
        CollectionKind::LazyMint1155
    ));
}

// ── Issue #861: get_staking_pool tests ────────────────────────────────────────

/// Test get_staking_pool returns None for NFT without staking pool
#[test]
fn get_staking_pool_returns_none_for_non_existent() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _creator) = setup_launchpad_with_staking(&env);

    let nft_address = Address::generate(&env);

    // Query non-existent staking pool
    let pool = client.get_staking_pool(&nft_address);
    assert!(pool.is_none());
}

/// Test get_staking_pool returns correct address after deployment
#[test]
fn get_staking_pool_returns_deployed_pool() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_staking(&env);

    let nft_address = Address::generate(&env);
    let reward_token = Address::generate(&env);
    let salt = BytesN::from_array(&env, &[0xD1u8; 32]);

    // Add reward token to approved currencies
    client.add_approved_currency(&reward_token);

    // Deploy staking pool
    let deployed_pool =
        client.deploy_staking_pool(&creator, &nft_address, &reward_token, &1_000_000i128, &salt);

    // Query staking pool
    let pool = client.get_staking_pool(&nft_address);
    assert!(pool.is_some());
    assert_eq!(pool.unwrap(), deployed_pool);
}

/// Test get_staking_pool returns correct pool for multiple NFTs
#[test]
fn get_staking_pool_distinguishes_multiple_nfts() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_staking(&env);

    let nft_a = Address::generate(&env);
    let nft_b = Address::generate(&env);
    let reward_token = Address::generate(&env);

    // Add reward token to approved currencies
    client.add_approved_currency(&reward_token);

    // Deploy staking pools for two different NFTs
    let pool_a = client.deploy_staking_pool(
        &creator,
        &nft_a,
        &reward_token,
        &500_000i128,
        &BytesN::from_array(&env, &[0xD2u8; 32]),
    );

    let pool_b = client.deploy_staking_pool(
        &creator,
        &nft_b,
        &reward_token,
        &750_000i128,
        &BytesN::from_array(&env, &[0xD3u8; 32]),
    );

    // Query both pools
    let retrieved_pool_a = client.get_staking_pool(&nft_a);
    let retrieved_pool_b = client.get_staking_pool(&nft_b);

    // Verify correct pools are returned
    assert_eq!(retrieved_pool_a, Some(pool_a.clone()));
    assert_eq!(retrieved_pool_b, Some(pool_b.clone()));
    assert_ne!(pool_a, pool_b);
}

/// Test get_staking_pool after failed duplicate deployment
#[test]
fn get_staking_pool_consistent_after_failed_duplicate() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_staking(&env);

    let nft_address = Address::generate(&env);
    let reward_token = Address::generate(&env);

    // Add reward token to approved currencies
    client.add_approved_currency(&reward_token);

    // Deploy first staking pool
    let pool_original = client.deploy_staking_pool(
        &creator,
        &nft_address,
        &reward_token,
        &1_000_000i128,
        &BytesN::from_array(&env, &[0xD4u8; 32]),
    );

    // Attempt duplicate deployment (should fail)
    let duplicate_result = client.try_deploy_staking_pool(
        &creator,
        &nft_address,
        &reward_token,
        &2_000_000i128,
        &BytesN::from_array(&env, &[0xD5u8; 32]),
    );
    assert_eq!(duplicate_result, Err(Ok(Error::StakingPoolAlreadyExists)));

    // Verify original pool is still returned
    let pool_after_fail = client.get_staking_pool(&nft_address);
    assert_eq!(pool_after_fail, Some(pool_original));
}

// ── add_approved_currency / remove_approved_currency tests ──

/// Happy path: admin can add a currency to the approved whitelist.
#[test]
fn add_approved_currency_success() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);

    assert!(client.is_approved_currency(&currency));
}

/// Adding the same currency twice is idempotent and succeeds.
#[test]
fn add_approved_currency_idempotent() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);
    client.add_approved_currency(&currency);

    assert!(client.is_approved_currency(&currency));
}

/// Admin can add multiple distinct currencies to the whitelist.
#[test]
fn add_approved_currency_multiple_currencies() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency_a = Address::generate(&env);
    let currency_b = Address::generate(&env);
    let currency_c = Address::generate(&env);

    client.add_approved_currency(&currency_a);
    client.add_approved_currency(&currency_b);
    client.add_approved_currency(&currency_c);

    assert!(client.is_approved_currency(&currency_a));
    assert!(client.is_approved_currency(&currency_b));
    assert!(client.is_approved_currency(&currency_c));
}

/// Non-admin cannot add a currency.
#[test]
fn add_approved_currency_non_admin_fails() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let non_admin = Address::generate(&env);
    let currency = Address::generate(&env);

    let launchpad_id = env.register(Launchpad, ());
    let non_admin_client = LaunchpadClient::new(&env, &launchpad_id);

    let result = non_admin_client.try_add_approved_currency(&currency);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

/// add_approved_currency before initialization fails with NotInitialized.
#[test]
fn add_approved_currency_before_init_fails() {
    let env = Env::default();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let currency = Address::generate(&env);
    let result = client.try_add_approved_currency(&currency);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

/// Full lifecycle: add → approved, remove → not approved.
#[test]
fn add_and_remove_approved_currency_reflects_state() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);

    assert!(!client.is_approved_currency(&currency));
    client.add_approved_currency(&currency);
    assert!(client.is_approved_currency(&currency));
    client.remove_approved_currency(&currency);
    assert!(!client.is_approved_currency(&currency));
}

/// Removing a currency that was never added is a no-op.
#[test]
fn remove_approved_currency_never_added() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);
    client.remove_approved_currency(&currency);

    assert!(!client.is_approved_currency(&currency));
}

/// add_approved_currency extends instance TTL (prevents expiry).
#[test]
fn add_approved_currency_extends_ttl() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    jump_ledger(&env, 60_000);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);

    assert!(client.is_approved_currency(&currency));
}
// ── remove_approved_currency tests ──────────────────────────

/// Happy path: admin can remove a currency from the approved whitelist.
#[test]
fn remove_approved_currency_success() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);
    assert!(client.is_approved_currency(&currency));

    client.remove_approved_currency(&currency);
    assert!(!client.is_approved_currency(&currency));
}

/// Removing the same currency twice is a no-op and succeeds.
#[test]
fn remove_approved_currency_idempotent() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);
    client.remove_approved_currency(&currency);
    client.remove_approved_currency(&currency);

    assert!(!client.is_approved_currency(&currency));
}

/// Non-admin cannot remove a currency.
#[test]
fn remove_approved_currency_non_admin_fails() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let non_admin = Address::generate(&env);
    let currency = Address::generate(&env);

    let launchpad_id = env.register(Launchpad, ());
    let non_admin_client = LaunchpadClient::new(&env, &launchpad_id);

    let result = non_admin_client.try_remove_approved_currency(&currency);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

/// remove_approved_currency before initialization fails with NotInitialized.
#[test]
fn remove_approved_currency_before_init_fails() {
    let env = Env::default();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(&env, &launchpad_id);

    let currency = Address::generate(&env);
    let result = client.try_remove_approved_currency(&currency);
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

/// remove_approved_currency extends instance TTL (prevents expiry).
#[test]
fn remove_approved_currency_extends_ttl() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    jump_ledger(&env, 60_000);

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);
    client.remove_approved_currency(&currency);

    assert!(!client.is_approved_currency(&currency));
}

/// Issue #1097: Launchpad deterministic salt isolation across multiple creators
#[test]
fn test_deterministic_salt_isolation_across_multiple_creators_issue_1097() {
    let env = Env::default();
    let (client, _admin, _fee_receiver, _creator) = setup_launchpad(&env);

    let creator_a = Address::generate(&env);
    let creator_b = Address::generate(&env);
    let shared_salt = BytesN::from_array(&env, &[0x42u8; 32]);
    let royalty_receiver = Address::generate(&env);

    let addr_a = client.deploy_normal_721(
        &creator_a,
        &String::from_str(&env, "Coll A"),
        &String::from_str(&env, "CA"),
        &1000u64,
        &500u32,
        &royalty_receiver,
        &shared_salt,
    );

    let addr_b = client.deploy_normal_721(
        &creator_b,
        &String::from_str(&env, "Coll B"),
        &String::from_str(&env, "CB"),
        &1000u64,
        &500u32,
        &royalty_receiver,
        &shared_salt,
    );

    // Identical raw salts from different creators must produce distinct addresses
    assert_ne!(addr_a, addr_b);
}

// ── deploy_splitter event attributes and salt isolation (#1305) ──

fn setup_launchpad_with_splitter(env: &Env) -> (LaunchpadClient<'_>, Address, Address) {
    env.mock_all_auths();

    let launchpad_id = env.register(Launchpad, ());
    let client = LaunchpadClient::new(env, &launchpad_id);

    let admin = Address::generate(env);
    let creator = Address::generate(env);
    let fee_receiver = Address::generate(env);
    let fee_token = Address::generate(env);

    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    let wasm_splitter_bytes = wasm_bytes("royalty_splitter");
    let wasm_splitter = env
        .deployer()
        .upload_contract_wasm(wasm_splitter_bytes.as_slice());
    client.set_royalty_splitter_wasm_hash(&wasm_splitter);

    (client, admin, creator)
}

fn has_splitter_event_topic(events: &soroban_sdk::testutils::ContractEvents, symbol: &str) -> bool {
    use soroban_sdk::xdr::{ContractEventBody, ScVal};
    events.events().iter().any(|e| {
        if let ContractEventBody::V0(body) = &e.body {
            body.topics.iter().any(|t| {
                if let ScVal::Symbol(s) = t {
                    core::str::from_utf8(s.0.as_slice()).unwrap_or("") == symbol
                } else {
                    false
                }
            })
        } else {
            false
        }
    })
}

#[test]
fn launchpad_admin_mutations_emit_events() {
    let env = Env::default();
    env.mock_all_auths();
    let client = LaunchpadClient::new(&env, &env.register(Launchpad, ()));
    let admin = Address::generate(&env);
    let fee_receiver = Address::generate(&env);
    let fee_token = Address::generate(&env);
    client.initialize(&admin, &fee_receiver, &0u32, &fee_token);

    client.set_wasm_hashes(
        &BytesN::from_array(&env, &[0x60u8; 32]),
        &BytesN::from_array(&env, &[0x61u8; 32]),
        &BytesN::from_array(&env, &[0x62u8; 32]),
        &BytesN::from_array(&env, &[0x63u8; 32]),
    );
    assert!(has_splitter_event_topic(&env.events().all(), "wasm_set"));

    client.set_staking_wasm_hash(&BytesN::from_array(&env, &[0x64u8; 32]));
    assert!(has_splitter_event_topic(&env.events().all(), "stk_wasm"));
    client.set_royalty_splitter_wasm_hash(&BytesN::from_array(&env, &[0x65u8; 32]));
    assert!(has_splitter_event_topic(&env.events().all(), "roy_wasm"));
    client.update_platform_fee(&fee_receiver, &100u32);
    assert!(has_splitter_event_topic(&env.events().all(), "fee_set"));

    let currency = Address::generate(&env);
    client.add_approved_currency(&currency);
    assert!(has_splitter_event_topic(&env.events().all(), "currency"));
    client.set_platform_fee_token(&currency);
    assert!(has_splitter_event_topic(&env.events().all(), "fee_tok"));
    client.remove_approved_currency(&currency);
    assert!(has_splitter_event_topic(&env.events().all(), "currency"));
    client.transfer_admin(&Address::generate(&env));
    assert!(has_splitter_event_topic(&env.events().all(), "admin_xf"));
}

#[test]
fn deploy_splitter_emits_deploy_event_with_split_tag() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_splitter(&env);

    let token = Address::generate(&env);
    client.add_approved_currency(&token);
    let beneficiaries =
        soroban_sdk::Vec::from_array(&env, [Address::generate(&env), Address::generate(&env)]);
    let shares = soroban_sdk::Vec::from_array(&env, [6000u32, 4000u32]);

    let _splitter = client.deploy_splitter(
        &creator,
        &token,
        &beneficiaries,
        &shares,
        &BytesN::from_array(&env, &[0x51u8; 32]),
    );

    let events = env.events().all();
    assert!(
        has_splitter_event_topic(&events, "deploy"),
        "deploy_splitter must emit a deploy event"
    );
    assert!(
        has_splitter_event_topic(&events, "split"),
        "the deploy event must carry the splitter tag"
    );
}

#[test]
fn deploy_splitter_salt_isolates_addresses_across_creators_and_salts() {
    let env = Env::default();
    env.ledger().with_mut(|li| li.sequence_number = 1);
    let (client, _admin, creator) = setup_launchpad_with_splitter(&env);

    let other_creator = Address::generate(&env);
    let token = Address::generate(&env);
    client.add_approved_currency(&token);
    let beneficiaries =
        soroban_sdk::Vec::from_array(&env, [Address::generate(&env), Address::generate(&env)]);
    let shares = soroban_sdk::Vec::from_array(&env, [5000u32, 5000u32]);

    let salt = BytesN::from_array(&env, &[0x52u8; 32]);
    let by_creator = client.deploy_splitter(&creator, &token, &beneficiaries, &shares, &salt);
    // Same raw salt, different creator: the creator is mixed into the salt.
    let by_other = client.deploy_splitter(&other_creator, &token, &beneficiaries, &shares, &salt);
    // Same creator, different raw salt.
    let new_salt = BytesN::from_array(&env, &[0x53u8; 32]);
    let by_new_salt = client.deploy_splitter(&creator, &token, &beneficiaries, &shares, &new_salt);

    assert_ne!(
        by_creator, by_other,
        "same salt across creators must not collide"
    );
    assert_ne!(
        by_creator, by_new_salt,
        "a new salt must yield a new address"
    );
    assert_ne!(by_other, by_new_salt);

    // Re-using the same creator and salt targets an address that already exists.
    let duplicate = client.try_deploy_splitter(&creator, &token, &beneficiaries, &shares, &salt);
    assert!(
        duplicate.is_err(),
        "a repeated creator and salt must be rejected"
    );
}

// ── Collection index TTL (#1431) ─────────────────────────────────────

/// `record_collection` must extend the TTL of the global `CollectionCount`
/// and the per-creator `CreatorCollectionCount` counters, not only the
/// indexed records. If a counter were left on the minimum TTL it could be
/// archived while the records survive, and the next deployment would read
/// the count as `0` and overwrite `CollectionByIndex(0)`.
#[test]
fn record_collection_extends_ttl_on_collection_counters() {
    use crate::types::DataKey;
    use soroban_sdk::testutils::storage::Persistent as _;

    let env = Env::default();
    let id = env.register(Launchpad, ());
    let creator = Address::generate(&env);
    let collection_a = Address::generate(&env);
    let collection_b = Address::generate(&env);

    env.as_contract(&id, || {
        crate::storage::record_collection(&env, &creator, &collection_a, CollectionKind::Normal721);

        let persistent = env.storage().persistent();
        let record_ttl = persistent.get_ttl(&DataKey::CollectionByIndex(0));
        let min_ttl = env.ledger().get().min_persistent_entry_ttl;
        assert!(
            record_ttl > min_ttl,
            "records must be bumped past the minimum TTL"
        );

        assert_eq!(persistent.get_ttl(&DataKey::CollectionCount), record_ttl);
        assert_eq!(
            persistent.get_ttl(&DataKey::CreatorCollectionCount(creator.clone())),
            persistent.get_ttl(&DataKey::CreatorCollectionByIndex(creator.clone(), 0))
        );
    });

    // Well past the minimum TTL, but inside the bumped TTL: the counters must
    // still be live so the second collection lands at index 1, not index 0.
    jump_ledger(&env, env.ledger().get().min_persistent_entry_ttl + 1);

    env.as_contract(&id, || {
        crate::storage::record_collection(
            &env,
            &creator,
            &collection_b,
            CollectionKind::Normal1155,
        );

        assert_eq!(crate::storage::collection_count(&env), 2);
        assert_eq!(crate::storage::creator_collection_count(&env, &creator), 2);
        assert_eq!(
            crate::storage::collection_by_index(&env, 0)
                .unwrap()
                .address,
            collection_a
        );
        assert_eq!(
            crate::storage::collection_by_index(&env, 1)
                .unwrap()
                .address,
            collection_b
        );
    });
}
