use crate::types::StakedPosition;
use soroban_sdk::{contracttype, Address, Env, Vec};

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    StakedPosition(Address, Address, u64),
    UserStakes(Address),
    RewardConfig,
    TotalStaked,
    Admin,
    IsPaused,
    Stakers,
    Initialized,
    NftAddress,
    RewardToken,
}

pub const LEDGER_TTL_BUMP: u32 = 432_000;
pub const LEDGER_TTL_THRESHOLD: u32 = 144_000;
pub const INSTANCE_TTL_BUMP: u32 = 432_000;
pub const INSTANCE_TTL_THRESHOLD: u32 = 144_000;

pub fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_TTL_THRESHOLD, INSTANCE_TTL_BUMP);
}

pub fn save_staked_position(env: &Env, key: &DataKey, position: &StakedPosition) {
    env.storage().persistent().set(key, position);
    env.storage()
        .persistent()
        .extend_ttl(key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
}

pub fn load_staked_position(env: &Env, key: &DataKey) -> Option<StakedPosition> {
    let res = env
        .storage()
        .persistent()
        .get::<DataKey, StakedPosition>(key);
    if res.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    }
    res
}

pub fn remove_staked_position(env: &Env, key: &DataKey) {
    env.storage().persistent().remove(key);
}

pub fn add_user_stake(env: &Env, user: &Address, position_key: DataKey) {
    let key = DataKey::UserStakes(user.clone());
    let mut stakes = env
        .storage()
        .persistent()
        .get::<_, Vec<DataKey>>(&key)
        .unwrap_or_else(|| Vec::new(env));
    let was_empty = stakes.is_empty();
    stakes.push_back(position_key);
    env.storage().persistent().set(&key, &stakes);
    env.storage()
        .persistent()
        .extend_ttl(&key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    if was_empty {
        let mut stakers = get_stakers(env);
        if !stakers.iter().any(|s| s == *user) {
            stakers.push_back(user.clone());
            env.storage().persistent().set(&DataKey::Stakers, &stakers);
            env.storage().persistent().extend_ttl(
                &DataKey::Stakers,
                LEDGER_TTL_THRESHOLD,
                LEDGER_TTL_BUMP,
            );
        }
    }
}

pub fn get_user_stakes(env: &Env, user: &Address) -> Vec<DataKey> {
    let key = DataKey::UserStakes(user.clone());
    let stakes = env
        .storage()
        .persistent()
        .get::<_, Vec<DataKey>>(&key)
        .unwrap_or_else(|| Vec::new(env));

    if env.storage().persistent().has(&key) {
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    }

    stakes
}

pub fn remove_user_stake(env: &Env, user: &Address, position_key: &DataKey) {
    let key = DataKey::UserStakes(user.clone());
    let stakes = env
        .storage()
        .persistent()
        .get::<_, Vec<DataKey>>(&key)
        .unwrap_or_else(|| Vec::new(env));
    let mut updated = Vec::new(env);
    for s in stakes.iter() {
        let same = match (s.clone(), position_key) {
            (DataKey::StakedPosition(a1, b1, c1), DataKey::StakedPosition(a2, b2, c2)) => {
                a1 == *a2 && b1 == *b2 && c1 == *c2
            }
            _ => false,
        };
        if !same {
            updated.push_back(s);
        }
    }
    env.storage().persistent().set(&key, &updated);
    env.storage()
        .persistent()
        .extend_ttl(&key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    if updated.is_empty() {
        let stakers = get_stakers(env);
        let mut next_stakers = Vec::new(env);
        for s in stakers.iter() {
            if s != *user {
                next_stakers.push_back(s);
            }
        }
        env.storage()
            .persistent()
            .set(&DataKey::Stakers, &next_stakers);
        env.storage().persistent().extend_ttl(
            &DataKey::Stakers,
            LEDGER_TTL_THRESHOLD,
            LEDGER_TTL_BUMP,
        );
    }
}

pub fn get_stakers(env: &Env) -> Vec<Address> {
    let stakers = env
        .storage()
        .persistent()
        .get::<DataKey, Vec<Address>>(&DataKey::Stakers)
        .unwrap_or_else(|| Vec::new(env));
    if env.storage().persistent().has(&DataKey::Stakers) {
        env.storage().persistent().extend_ttl(
            &DataKey::Stakers,
            LEDGER_TTL_THRESHOLD,
            LEDGER_TTL_BUMP,
        );
    }
    stakers
}

pub fn set_total_staked(env: &Env, count: u64) {
    env.storage()
        .persistent()
        .set(&DataKey::TotalStaked, &count);
    env.storage().persistent().extend_ttl(
        &DataKey::TotalStaked,
        LEDGER_TTL_THRESHOLD,
        LEDGER_TTL_BUMP,
    );
}

pub fn get_total_staked(env: &Env) -> u64 {
    if env.storage().persistent().has(&DataKey::TotalStaked) {
        env.storage().persistent().extend_ttl(
            &DataKey::TotalStaked,
            LEDGER_TTL_THRESHOLD,
            LEDGER_TTL_BUMP,
        );
    }
    env.storage()
        .persistent()
        .get::<DataKey, u64>(&DataKey::TotalStaked)
        .unwrap_or(0)
}

pub fn is_initialized(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&DataKey::Initialized)
        .unwrap_or(false)
}

pub fn set_initialized(env: &Env) {
    env.storage().instance().set(&DataKey::Initialized, &true);
}

pub fn set_nft_address(env: &Env, addr: &Address) {
    env.storage().instance().set(&DataKey::NftAddress, addr);
}

pub fn get_nft_address(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::NftAddress)
}

pub fn set_reward_token(env: &Env, addr: &Address) {
    env.storage().instance().set(&DataKey::RewardToken, addr);
}

pub fn get_reward_token(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::RewardToken)
}

pub fn set_reward_config(env: &Env, config: &crate::types::RewardConfig) {
    env.storage()
        .persistent()
        .set(&DataKey::RewardConfig, config);
    env.storage().persistent().extend_ttl(
        &DataKey::RewardConfig,
        LEDGER_TTL_THRESHOLD,
        LEDGER_TTL_BUMP,
    );
}

pub fn get_reward_config(env: &Env) -> Option<crate::types::RewardConfig> {
    let config = env
        .storage()
        .persistent()
        .get::<DataKey, crate::types::RewardConfig>(&DataKey::RewardConfig);
    if config.is_some() {
        env.storage().persistent().extend_ttl(
            &DataKey::RewardConfig,
            LEDGER_TTL_THRESHOLD,
            LEDGER_TTL_BUMP,
        );
    }
    config
}
