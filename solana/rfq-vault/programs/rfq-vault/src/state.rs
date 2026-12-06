use anchor_lang::prelude::*;

use crate::constants::MAX_EXECUTORS;

#[account]
#[derive(InitSpace)]
pub struct Config {
    pub owner: Pubkey,
    pub pending_owner: Pubkey,
    /// Ethereum address of the solver secp256k1 key.
    pub solver: [u8; 20],
    /// Mixed into every signed message; unique per deployment.
    pub domain_salt: [u8; 32],
    /// Keys allowed to execute swap fulfils (the relayer sponsor). Unused slots are the default key.
    pub executors: [Pubkey; MAX_EXECUTORS],
    pub guardian: Pubkey,
    pub operator: Pubkey,
    /// USDC token account that rebalancing withdrawals are sent to.
    pub rebalance_destination: Pubkey,
    /// Receives the rent of closed markers.
    pub rent_receiver: Pubkey,
    pub usdc_mint: Pubkey,
    pub paused: bool,
    pub deposits_paused: bool,
    pub bump: u8,
    pub vault_bump: u8,
}

impl Config {
    pub fn is_executor(&self, key: &Pubkey) -> bool {
        *key != Pubkey::default() && self.executors.contains(key)
    }
}

/// Set between a swap begin and end instruction in the same transaction. While active, every other
/// vault instruction refuses to run, so nothing can be nested inside a measured swap.
#[account]
#[derive(InitSpace)]
pub struct Guard {
    pub state: u8,
    pub quote_id: [u8; 32],
    /// Account whose balance is measured: the vault USDC account, or the receiver's output account.
    pub watched: Pubkey,
    pub balance_before: u64,
    pub min_amount: u64,
    pub native: bool,
    /// Depositor for a swap deposit, receiver for a swap fulfil.
    pub party: Pubkey,
    pub mint: Pubkey,
    /// Swap fulfil only: USDC sent to the executor, and the executor.
    pub usdc_amount: u64,
    pub executor: Pubkey,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct QuoteMarker {
    pub state: u8,
    pub settle_deadline: u32,
}
