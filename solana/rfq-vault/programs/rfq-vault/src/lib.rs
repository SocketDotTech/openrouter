pub mod constants;
pub mod error;
pub mod events;
pub mod instructions;
pub mod quote_id;
pub mod signature;
pub mod state;
pub mod utils;

use anchor_lang::prelude::*;

pub use constants::*;
pub use instructions::*;
pub use state::*;

declare_id!("RFQZUZRw2kkz88cxBQNQjfqPHFQTXhZYetEdZ5ctDnP");

#[program]
pub mod rfq_vault {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, params: InitializeParams) -> Result<()> {
        instructions::initialize::handle_initialize(ctx, params)
    }

    pub fn deposit(
        ctx: Context<Deposit>,
        quote_id: [u8; 32],
        amount: u64,
        fee_amount: u64,
    ) -> Result<()> {
        instructions::deposit::handle_deposit(ctx, quote_id, amount, fee_amount)
    }

    pub fn begin_swap_deposit(
        ctx: Context<BeginSwapDeposit>,
        quote_id: [u8; 32],
        min_amount: u64,
    ) -> Result<()> {
        instructions::swap_deposit::handle_begin_swap_deposit(ctx, quote_id, min_amount)
    }

    pub fn end_swap_deposit(ctx: Context<EndSwapDeposit>, quote_id: [u8; 32]) -> Result<()> {
        instructions::swap_deposit::handle_end_swap_deposit(ctx, quote_id)
    }

    pub fn fulfil(
        ctx: Context<PayOut>,
        quote_id: [u8; 32],
        amount: u64,
        signature: [u8; 65],
    ) -> Result<()> {
        instructions::settle::handle_fulfil(ctx, quote_id, amount, signature)
    }

    pub fn refund(
        ctx: Context<PayOut>,
        quote_id: [u8; 32],
        amount: u64,
        signature: [u8; 65],
    ) -> Result<()> {
        instructions::settle::handle_refund(ctx, quote_id, amount, signature)
    }

    pub fn mark_for_refund(
        ctx: Context<MarkForRefund>,
        quote_id: [u8; 32],
        signature: [u8; 65],
    ) -> Result<()> {
        instructions::settle::handle_mark_for_refund(ctx, quote_id, signature)
    }

    pub fn begin_swap_fulfil(
        ctx: Context<BeginSwapFulfil>,
        quote_id: [u8; 32],
        usdc_amount: u64,
        output_mint: Pubkey,
        min_output: u64,
        signature: [u8; 65],
    ) -> Result<()> {
        instructions::swap_fulfil::handle_begin_swap_fulfil(
            ctx,
            quote_id,
            usdc_amount,
            output_mint,
            min_output,
            signature,
        )
    }

    pub fn end_swap_fulfil(ctx: Context<EndSwapFulfil>, quote_id: [u8; 32]) -> Result<()> {
        instructions::swap_fulfil::handle_end_swap_fulfil(ctx, quote_id)
    }

    pub fn close_markers<'info>(ctx: Context<'info, CloseMarkers<'info>>) -> Result<()> {
        instructions::close_markers::handle_close_markers(ctx)
    }

    pub fn set_config(ctx: Context<OwnerOnly>, update: ConfigUpdate) -> Result<()> {
        instructions::admin::handle_set_config(ctx, update)
    }

    pub fn propose_owner(ctx: Context<OwnerOnly>, new_owner: Pubkey) -> Result<()> {
        instructions::admin::handle_propose_owner(ctx, new_owner)
    }

    pub fn accept_owner(ctx: Context<AcceptOwner>) -> Result<()> {
        instructions::admin::handle_accept_owner(ctx)
    }

    pub fn pause(ctx: Context<Pause>, deposits_only: bool) -> Result<()> {
        instructions::admin::handle_pause(ctx, deposits_only)
    }

    pub fn unpause(ctx: Context<OwnerOnly>) -> Result<()> {
        instructions::admin::handle_unpause(ctx)
    }

    pub fn withdraw_for_rebalance(ctx: Context<WithdrawForRebalance>, amount: u64) -> Result<()> {
        instructions::admin::handle_withdraw_for_rebalance(ctx, amount)
    }

    pub fn rescue(ctx: Context<Rescue>, amount: u64) -> Result<()> {
        instructions::admin::handle_rescue(ctx, amount)
    }
}
