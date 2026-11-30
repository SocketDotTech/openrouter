use anchor_lang::prelude::*;

#[event]
pub struct Deposited {
    pub quote_id: [u8; 32],
    pub amount: u64,
    pub depositor: Pubkey,
    pub fee_amount: u64,
    pub fee_receiver: Pubkey,
    pub swapped: bool,
}

#[event]
pub struct Fulfilled {
    pub quote_id: [u8; 32],
    pub mint: Pubkey,
    pub amount: u64,
    pub receiver: Pubkey,
}

#[event]
pub struct MarkedForRefund {
    pub quote_id: [u8; 32],
}

#[event]
pub struct Refunded {
    pub quote_id: [u8; 32],
    pub amount: u64,
    pub receiver: Pubkey,
}

/// Swap fulfil: `usdc_amount` left the vault to the executor and the receiver got `amount` of `mint`.
#[event]
pub struct SwapFulfilled {
    pub quote_id: [u8; 32],
    pub usdc_amount: u64,
    pub executor: Pubkey,
    pub mint: Pubkey,
    pub amount: u64,
    pub receiver: Pubkey,
}

#[event]
pub struct ConfigUpdated {
    pub update: crate::instructions::admin::ConfigUpdate,
}

#[event]
pub struct OwnerProposed {
    pub owner: Pubkey,
    pub pending_owner: Pubkey,
}

#[event]
pub struct OwnerAccepted {
    pub owner: Pubkey,
}

#[event]
pub struct PauseChanged {
    pub paused: bool,
    pub deposits_paused: bool,
    pub by: Pubkey,
}

#[event]
pub struct RebalanceWithdrawn {
    pub amount: u64,
    pub destination: Pubkey,
}

#[event]
pub struct Rescued {
    pub mint: Pubkey,
    pub from: Pubkey,
    pub to: Pubkey,
    pub amount: u64,
}
