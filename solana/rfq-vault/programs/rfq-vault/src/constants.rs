use anchor_lang::prelude::*;

#[constant]
pub const CONFIG_SEED: &[u8] = b"config";
#[constant]
pub const VAULT_SEED: &[u8] = b"vault";
#[constant]
pub const GUARD_SEED: &[u8] = b"guard";
#[constant]
pub const QUOTE_SEED: &[u8] = b"quote";

/// Domain prefix of every solver-signed message.
pub const DOMAIN: &[u8] = b"BUNGEE_RFQ_VAULT_SOLANA_V1";

/// quoteId layout: version (1) | deposit_deadline u32 BE (4) | settle_deadline u32 BE (4) | random (23).
pub const QUOTE_ID_VERSION: u8 = 1;

/// A marker can be closed only this long after its settle deadline. Covers on-chain clock quirks;
/// it does not affect double-spend safety, because signed actions need `now <= settle_deadline`.
pub const CLOSE_MARGIN_SECONDS: i64 = 86_400;

/// Signed actions are rejected when the quote's settle deadline is further ahead than this.
/// It only caps how long marker rent can stay locked if a quoteId carries a wrong deadline.
pub const MAX_SETTLE_AHEAD_SECONDS: i64 = 30 * 86_400;

pub const ACTION_FULFIL: u8 = 1;
pub const ACTION_REFUND: u8 = 2;
pub const ACTION_SWAP_FULFIL: u8 = 3;
pub const ACTION_MARK_FOR_REFUND: u8 = 4;

pub const MARKER_FULFILLED: u8 = 1;
pub const MARKER_MARKED_FOR_REFUND: u8 = 2;
pub const MARKER_REFUNDED: u8 = 3;

pub const GUARD_IDLE: u8 = 0;
pub const GUARD_SWAP_DEPOSIT: u8 = 1;
pub const GUARD_SWAP_FULFIL: u8 = 2;

pub const MAX_EXECUTORS: usize = 4;

/// `output_mint` value meaning native SOL in swap fulfils.
pub const NATIVE_SOL: Pubkey = Pubkey::new_from_array([0u8; 32]);
