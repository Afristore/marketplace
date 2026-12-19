use soroban_sdk::{contract, contractimpl, panic_with_error, Address, Env, IntoVal, Vec};

use crate::events::*;
use crate::storage::*;
use crate::types::*;

const MAX_REWARD_RATE: i128 = 1_000_000_000_000_000;

#[contract]
pub struct NftStaking;

#[contractimpl]
impl NftStaking {
    /// One-shot initializer called by the Launchpad factory after clone deploy.
    /// Locks in the NFT collection, reward token, and emission rate for this pool.
    pub fn init(
        env: Env,
        admin: Address,
        nft_address: Address,
        reward_token: Address,
        reward_rate: i128,
    ) {
        admin.require_auth();
        if is_initialized(&env) {
            panic_with_error!(&env, StakingError::AlreadyInitialized);
        }
        if reward_rate <= 0 {
            panic_with_error!(&env, StakingError::InvalidRewardRate);
        }
        if reward_rate > MAX_REWARD_RATE {
            panic_with_error!(&env, StakingError::RewardRateTooHigh);
        }

        set_initialized(&env);
        env.storage().persistent().set(&DataKey::Admin, &admin);
        set_nft_address(&env, &nft_address);
        set_reward_token(&env, &reward_token);
        set_reward_config(
            &env,
            &RewardConfig {
                rewards_per_second: reward_rate,
            },
        );
        extend_instance_ttl(&env);
        env.storage().persistent().extend_ttl(
            &DataKey::Admin,
            LEDGER_TTL_THRESHOLD,
            LEDGER_TTL_BUMP,
        );
    }

    pub fn set_admin(env: Env, admin: Address) {
        extend_instance_ttl(&env);
        Self::require_admin(&env);
        admin.require_auth();
        let key = DataKey::Admin;
        env.storage().persistent().set(&key, &admin);
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    }

    pub fn get_admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        let admin = env
            .storage()
            .persistent()
            .get::<_, Address>(&DataKey::Admin);
        if admin.is_some() {
            env.storage().persistent().extend_ttl(
                &DataKey::Admin,
                LEDGER_TTL_THRESHOLD,
                LEDGER_TTL_BUMP,
            );
        }
        admin
    }

    pub fn get_nft_address(env: Env) -> Address {
        extend_instance_ttl(&env);
        get_nft_address(&env)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized))
    }

    pub fn get_reward_token(env: Env) -> Address {
        extend_instance_ttl(&env);
        get_reward_token(&env)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized))
    }

    pub fn get_reward_rate(env: Env) -> i128 {
        extend_instance_ttl(&env);
        get_reward_config(&env)
            .map(|c| c.rewards_per_second)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized))
    }

    pub fn update_reward_rate(env: Env, new_rate: i128) {
        extend_instance_ttl(&env);
        Self::require_admin(&env);
        if !is_initialized(&env) {
            panic_with_error!(&env, StakingError::NotInitialized);
        }
        if new_rate <= 0 {
            panic_with_error!(&env, StakingError::InvalidDuration);
        }
        if new_rate > MAX_REWARD_RATE {
            panic_with_error!(&env, StakingError::RewardRateTooHigh);
        }

        let old_rate = Self::rewards_per_second(&env);
        let now = env.ledger().timestamp();
        for staker in get_stakers(&env).iter() {
            for key in get_user_stakes(&env, &staker).iter() {
                if let Some(mut position) = load_staked_position(&env, &key) {
                    let elapsed = now.saturating_sub(position.staked_at);
                    position.rewards_earned +=
                        (elapsed as i128) * old_rate * (position.amount as i128);
                    position.staked_at = now;
                    save_staked_position(&env, &key, &position);
                }
            }
        }

        set_reward_config(
            &env,
            &RewardConfig {
                rewards_per_second: new_rate,
            },
        );

        RewardRateUpdatedEvent {
            old_rate,
            new_rate,
            timestamp: now,
        }
        .publish(&env);
    }

    pub fn withdraw_rewards(env: Env, recipient: Address, amount: i128) {
        extend_instance_ttl(&env);
        Self::require_admin(&env);
        if amount <= 0 {
            panic_with_error!(&env, StakingError::InvalidAmount);
        }

        let reward_token_addr = get_reward_token(&env)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized));
        let token_client = soroban_sdk::token::TokenClient::new(&env, &reward_token_addr);
        let balance = token_client.balance(&env.current_contract_address());
        if balance < amount {
            panic_with_error!(&env, StakingError::InsufficientRewardBalance);
        }

        token_client.transfer(&env.current_contract_address(), &recipient, &amount);

        RewardsWithdrawnEvent {
            recipient,
            amount,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);
    }

    fn require_admin(env: &Env) {
        let admin = Self::get_admin(env.clone())
            .unwrap_or_else(|| panic_with_error!(env, StakingError::Unauthorized));
        admin.require_auth();
    }

    fn rewards_per_second(env: &Env) -> i128 {
        get_reward_config(env)
            .map(|c| c.rewards_per_second)
            .unwrap_or(0)
    }

    fn require_pool_nft(env: &Env, token_address: &Address) {
        let expected = get_nft_address(env)
            .unwrap_or_else(|| panic_with_error!(env, StakingError::NotInitialized));
        if *token_address != expected {
            panic_with_error!(env, StakingError::InvalidToken);
        }
    }

    pub fn set_paused(env: Env, paused: bool) {
        extend_instance_ttl(&env);
        Self::require_admin(&env);
        let key = DataKey::IsPaused;
        env.storage().persistent().set(&key, &paused);
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_TTL_THRESHOLD, LEDGER_TTL_BUMP);
    }

    pub fn is_paused(env: Env) -> bool {
        extend_instance_ttl(&env);
        let paused = env
            .storage()
            .persistent()
            .get::<DataKey, bool>(&DataKey::IsPaused);
        if paused.is_some() {
            env.storage().persistent().extend_ttl(
                &DataKey::IsPaused,
                LEDGER_TTL_THRESHOLD,
                LEDGER_TTL_BUMP,
            );
        }
        paused.unwrap_or(false)
    }

    pub fn stake(env: Env, user: Address, token_address: Address, token_id: u64) {
        Self::stake_erc721(env, user, token_address, token_id);
    }

    pub fn stake_erc721(env: Env, user: Address, token_address: Address, token_id: u64) {
        extend_instance_ttl(&env);
        if Self::is_paused(env.clone()) {
            panic_with_error!(&env, StakingError::ContractPaused);
        }
        user.require_auth();
        Self::require_pool_nft(&env, &token_address);

        let position_key = DataKey::StakedPosition(user.clone(), token_address.clone(), token_id);

        if load_staked_position(&env, &position_key).is_some() {
            panic_with_error!(&env, StakingError::AlreadyStaked);
        }

        // User is the current owner; transfer directly without requiring a prior approve().
        env.invoke_contract::<()>(
            &token_address,
            &soroban_sdk::Symbol::new(&env, "transfer"),
            soroban_sdk::vec![
                &env,
                user.clone().into_val(&env),
                env.current_contract_address().into_val(&env),
                token_id.into_val(&env),
            ],
        );

        let position = StakedPosition {
            owner: user.clone(),
            token_address: token_address.clone(),
            token_id,
            amount: 1,
            staked_at: env.ledger().timestamp(),
            rewards_earned: 0,
        };

        save_staked_position(&env, &position_key, &position);
        add_user_stake(
            &env,
            &user,
            DataKey::StakedPosition(user.clone(), token_address.clone(), token_id),
        );
        set_total_staked(&env, get_total_staked(&env) + 1);

        StakedEvent {
            user,
            token_address,
            token_id,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);
    }

    pub fn stake_erc1155(
        env: Env,
        user: Address,
        token_address: Address,
        token_id: u64,
        amount: u64,
    ) {
        extend_instance_ttl(&env);
        if Self::is_paused(env.clone()) {
            panic_with_error!(&env, StakingError::ContractPaused);
        }
        if amount == 0 {
            panic_with_error!(&env, StakingError::InvalidAmount);
        }
        user.require_auth();
        Self::require_pool_nft(&env, &token_address);

        let position_key = DataKey::StakedPosition(user.clone(), token_address.clone(), token_id);

        if load_staked_position(&env, &position_key).is_some() {
            panic_with_error!(&env, StakingError::AlreadyStaked);
        }

        env.invoke_contract::<()>(
            &token_address,
            &soroban_sdk::Symbol::new(&env, "safe_transfer_from"),
            soroban_sdk::vec![
                &env,
                user.clone().into_val(&env),
                env.current_contract_address().into_val(&env),
                token_id.into_val(&env),
                (amount as i128).into_val(&env),
                soroban_sdk::Bytes::new(&env).into_val(&env),
            ],
        );

        let position = StakedPosition {
            owner: user.clone(),
            token_address: token_address.clone(),
            token_id,
            amount,
            staked_at: env.ledger().timestamp(),
            rewards_earned: 0,
        };

        save_staked_position(&env, &position_key, &position);
        add_user_stake(
            &env,
            &user,
            DataKey::StakedPosition(user.clone(), token_address.clone(), token_id),
        );
        set_total_staked(&env, get_total_staked(&env) + amount);

        StakedEvent {
            user,
            token_address,
            token_id,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);
    }

    pub fn unstake(env: Env, user: Address, token_address: Address, token_id: u64) {
        Self::unstake_erc721(env, user, token_address, token_id);
    }

    pub fn unstake_erc721(env: Env, user: Address, token_address: Address, token_id: u64) {
        extend_instance_ttl(&env);
        user.require_auth();
        Self::require_pool_nft(&env, &token_address);

        let position_key = DataKey::StakedPosition(user.clone(), token_address.clone(), token_id);
        let position = load_staked_position(&env, &position_key)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotStaked));

        if position.owner != user {
            panic_with_error!(&env, StakingError::Unauthorized);
        }

        // Accrue any rewards still owed since the last checkpoint, then pay out
        // before the position record is wiped.
        let rate = Self::rewards_per_second(&env);
        let elapsed = env.ledger().timestamp() - position.staked_at;
        let pending = position.rewards_earned + (elapsed as i128) * rate;

        if pending > 0 {
            let reward_token_addr = get_reward_token(&env)
                .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized));
            let token_client = soroban_sdk::token::TokenClient::new(&env, &reward_token_addr);
            let balance = token_client.balance(&env.current_contract_address());
            if balance < pending {
                panic_with_error!(&env, StakingError::InsufficientRewardBalance);
            }
            token_client.transfer(&env.current_contract_address(), &user, &pending);
        }

        // Contract is the current owner; return the NFT directly.
        env.invoke_contract::<()>(
            &token_address,
            &soroban_sdk::Symbol::new(&env, "transfer"),
            soroban_sdk::vec![
                &env,
                env.current_contract_address().into_val(&env),
                user.clone().into_val(&env),
                token_id.into_val(&env),
            ],
        );

        remove_staked_position(&env, &position_key);
        remove_user_stake(&env, &user, &position_key);
        set_total_staked(&env, get_total_staked(&env).saturating_sub(1));

        UnstakedEvent {
            user,
            token_address,
            token_id,
            rewards_paid: pending,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);
    }

    pub fn unstake_erc1155(
        env: Env,
        user: Address,
        token_address: Address,
        token_id: u64,
        amount: u64,
    ) {
        extend_instance_ttl(&env);
        if amount == 0 {
            panic_with_error!(&env, StakingError::InvalidAmount);
        }
        user.require_auth();
        Self::require_pool_nft(&env, &token_address);

        let position_key = DataKey::StakedPosition(user.clone(), token_address.clone(), token_id);
        let mut position = load_staked_position(&env, &position_key)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotStaked));

        if position.owner != user {
            panic_with_error!(&env, StakingError::Unauthorized);
        }
        if amount > position.amount {
            panic_with_error!(&env, StakingError::InvalidAmount);
        }

        let rate = Self::rewards_per_second(&env);
        let elapsed = env.ledger().timestamp() - position.staked_at;
        let pending =
            position.rewards_earned + (elapsed as i128) * rate * (position.amount as i128);

        if pending > 0 {
            let reward_token_addr = get_reward_token(&env)
                .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized));
            let token_client = soroban_sdk::token::TokenClient::new(&env, &reward_token_addr);
            let balance = token_client.balance(&env.current_contract_address());
            if balance < pending {
                panic_with_error!(&env, StakingError::InsufficientRewardBalance);
            }
            token_client.transfer(&env.current_contract_address(), &user, &pending);
        }

        env.invoke_contract::<()>(
            &token_address,
            &soroban_sdk::Symbol::new(&env, "safe_transfer_from"),
            soroban_sdk::vec![
                &env,
                env.current_contract_address().into_val(&env),
                user.clone().into_val(&env),
                token_id.into_val(&env),
                (amount as i128).into_val(&env),
                soroban_sdk::Bytes::new(&env).into_val(&env),
            ],
        );

        position.amount -= amount;
        if position.amount == 0 {
            remove_staked_position(&env, &position_key);
            remove_user_stake(&env, &user, &position_key);
        } else {
            position.rewards_earned = 0;
            position.staked_at = env.ledger().timestamp();
            save_staked_position(&env, &position_key, &position);
        }
        set_total_staked(&env, get_total_staked(&env).saturating_sub(amount));

        UnstakedEvent {
            user,
            token_address,
            token_id,
            rewards_paid: pending,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);
    }

    pub fn claim_rewards(env: Env, user: Address) -> i128 {
        extend_instance_ttl(&env);
        if Self::is_paused(env.clone()) {
            panic_with_error!(&env, StakingError::ContractPaused);
        }
        user.require_auth();

        let rate = Self::rewards_per_second(&env);
        let stake_keys = get_user_stakes(&env, &user);
        let mut total_rewards: i128 = 0;
        let mut positions = Vec::new(&env);

        for key in stake_keys.iter() {
            if let Some(position) = load_staked_position(&env, &key) {
                let elapsed = env.ledger().timestamp() - position.staked_at;
                // Collect all pending rewards: previously accrued + newly elapsed.
                let claimable =
                    position.rewards_earned + (elapsed as i128) * rate * (position.amount as i128);
                total_rewards += claimable;
                positions.push_back((key, position));
            }
        }

        if total_rewards <= 0 {
            panic_with_error!(&env, StakingError::NoRewardsToClaim);
        }

        for (key, mut position) in positions.iter() {
            // Reset only after confirming the claim has a positive payout.
            position.rewards_earned = 0;
            position.staked_at = env.ledger().timestamp();
            save_staked_position(&env, &key, &position);
        }

        let reward_token_addr = get_reward_token(&env)
            .unwrap_or_else(|| panic_with_error!(&env, StakingError::NotInitialized));
        let token_client = soroban_sdk::token::TokenClient::new(&env, &reward_token_addr);
        let balance = token_client.balance(&env.current_contract_address());
        if balance < total_rewards {
            panic_with_error!(&env, StakingError::InsufficientRewardBalance);
        }
        token_client.transfer(&env.current_contract_address(), &user, &total_rewards);

        RewardsClaimedEvent {
            user,
            amount: total_rewards,
            timestamp: env.ledger().timestamp(),
        }
        .publish(&env);

        total_rewards
    }

    pub fn get_staked_position(
        env: Env,
        user: Address,
        token_address: Address,
        token_id: u64,
    ) -> Option<StakedPosition> {
        extend_instance_ttl(&env);
        let key = DataKey::StakedPosition(user, token_address, token_id);
        load_staked_position(&env, &key)
    }

    pub fn get_user_stakes(env: Env, user: Address) -> soroban_sdk::Vec<StakedPosition> {
        extend_instance_ttl(&env);
        let keys = get_user_stakes(&env, &user);
        let mut positions = soroban_sdk::Vec::new(&env);
        for key in keys.iter() {
            if let Some(pos) = load_staked_position(&env, &key) {
                positions.push_back(pos);
            }
        }
        positions
    }

    pub fn total_staked(env: Env) -> u64 {
        extend_instance_ttl(&env);
        get_total_staked(&env)
    }

    pub fn calculate_rewards(env: Env, user: Address) -> i128 {
        extend_instance_ttl(&env);
        let rate = Self::rewards_per_second(&env);
        let stake_keys = get_user_stakes(&env, &user);
        let mut total: i128 = 0;
        for key in stake_keys.iter() {
            if let Some(position) = load_staked_position(&env, &key) {
                let elapsed = env.ledger().timestamp() - position.staked_at;
                // rewards_earned holds only the pending (not-yet-claimed) portion.
                total +=
                    (elapsed as i128) * rate * (position.amount as i128) + position.rewards_earned;
            }
        }
        total
    }
}
