use soroban_sdk::{symbol_short, Address, Env};

use crate::types::CollectionKind;

#[allow(deprecated)]
pub fn publish_deploy(
    env: &Env,
    tag: soroban_sdk::Symbol,
    creator: &Address,
    address: &Address,
    kind: &CollectionKind,
) {
    env.events().publish(
        (symbol_short!("deploy"), tag),
        (creator.clone(), address.clone(), kind.clone()),
    );
}

/// Emitted when a RoyaltySplitter is deployed. A splitter is not an NFT
/// collection, so the payload carries only `(creator, address)` and no
/// `CollectionKind`.
#[allow(deprecated)]
pub fn publish_deploy_splitter(env: &Env, creator: &Address, address: &Address) {
    env.events().publish(
        (symbol_short!("deploy"), symbol_short!("split")),
        (creator.clone(), address.clone()),
    );
}

#[allow(deprecated)]
pub fn publish_staking_deploy(
    env: &Env,
    creator: &Address,
    nft_address: &Address,
    pool_address: &Address,
) {
    env.events().publish(
        (symbol_short!("stake"), symbol_short!("pool")),
        (creator.clone(), nft_address.clone(), pool_address.clone()),
    );
}

#[allow(deprecated)]
pub fn publish_wasm_hashes(
    env: &Env,
    normal_721: &soroban_sdk::BytesN<32>,
    normal_1155: &soroban_sdk::BytesN<32>,
    lazy_721: &soroban_sdk::BytesN<32>,
    lazy_1155: &soroban_sdk::BytesN<32>,
) {
    env.events().publish(
        (symbol_short!("wasm_set"),),
        (
            normal_721.clone(),
            normal_1155.clone(),
            lazy_721.clone(),
            lazy_1155.clone(),
        ),
    );
}

#[allow(deprecated)]
pub fn publish_staking_wasm_hash(env: &Env, hash: &soroban_sdk::BytesN<32>) {
    env.events()
        .publish((symbol_short!("stk_wasm"),), hash.clone());
}

#[allow(deprecated)]
pub fn publish_royalty_splitter_wasm_hash(env: &Env, hash: &soroban_sdk::BytesN<32>) {
    env.events()
        .publish((symbol_short!("roy_wasm"),), hash.clone());
}

#[allow(deprecated)]
pub fn publish_admin_transfer(env: &Env, old_admin: &Address, new_admin: &Address) {
    env.events().publish(
        (symbol_short!("admin_xf"),),
        (old_admin.clone(), new_admin.clone()),
    );
}

#[allow(deprecated)]
pub fn publish_platform_fee(env: &Env, receiver: &Address, fee: u32) {
    env.events()
        .publish((symbol_short!("fee_set"),), (receiver.clone(), fee));
}

#[allow(deprecated)]
pub fn publish_platform_fee_token(env: &Env, token: &Address) {
    env.events()
        .publish((symbol_short!("fee_tok"),), token.clone());
}

#[allow(deprecated)]
pub fn publish_currency_approval(env: &Env, currency: &Address, approved: bool) {
    env.events()
        .publish((symbol_short!("currency"),), (currency.clone(), approved));
}
