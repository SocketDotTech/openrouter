use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token_interface::{Mint, TokenAccount, TokenInterface},
};

use crate::{
    constants::*,
    error::VaultError,
    events::{Fulfilled, MarkedForRefund, Refunded},
    quote_id,
    signature::{message_hash, verify_solver},
    state::{Config, Guard, QuoteMarker},
    utils::{require_idle, require_valid_receiver, transfer_from_vault},
};

/// Accounts for `fulfil` and `refund`: pay USDC from the vault to the receiver's USDC account,
/// creating that account if it is missing. The marker creation is the replay protection.
#[event_cpi]
#[derive(Accounts)]
#[instruction(quote_id: [u8; 32])]
pub struct PayOut<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Box<Account<'info, Config>>,
    #[account(seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    #[account(
        init,
        payer = payer,
        space = 8 + QuoteMarker::INIT_SPACE,
        seeds = [QUOTE_SEED, quote_id.as_ref()],
        bump,
    )]
    pub marker: Account<'info, QuoteMarker>,
    /// CHECK: vault PDA, signs the transfer.
    #[account(seeds = [VAULT_SEED], bump = config.vault_bump)]
    pub vault_authority: UncheckedAccount<'info>,
    #[account(
        mut,
        associated_token::mint = usdc_mint,
        associated_token::authority = vault_authority,
        associated_token::token_program = token_program,
    )]
    pub vault_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    /// CHECK: receiver wallet; covered by the solver signature.
    pub receiver: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = payer,
        associated_token::mint = usdc_mint,
        associated_token::authority = receiver,
        associated_token::token_program = token_program,
    )]
    pub receiver_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(address = config.usdc_mint @ VaultError::InvalidAccount)]
    pub usdc_mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(quote_id: [u8; 32])]
pub struct MarkForRefund<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Box<Account<'info, Config>>,
    #[account(seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    #[account(
        init,
        payer = payer,
        space = 8 + QuoteMarker::INIT_SPACE,
        seeds = [QUOTE_SEED, quote_id.as_ref()],
        bump,
    )]
    pub marker: Account<'info, QuoteMarker>,
    pub system_program: Program<'info, System>,
}

pub fn handle_fulfil(
    ctx: Context<PayOut>,
    quote_id: [u8; 32],
    amount: u64,
    signature: [u8; 65],
) -> Result<()> {
    pay_out(
        ctx.accounts,
        &quote_id,
        amount,
        &signature,
        ACTION_FULFIL,
        MARKER_FULFILLED,
    )?;
    let mint = ctx.accounts.usdc_mint.key();
    let receiver = ctx.accounts.receiver.key();
    emit_cpi!(Fulfilled {
        quote_id,
        mint,
        amount,
        receiver,
    });
    Ok(())
}

pub fn handle_refund(
    ctx: Context<PayOut>,
    quote_id: [u8; 32],
    amount: u64,
    signature: [u8; 65],
) -> Result<()> {
    pay_out(
        ctx.accounts,
        &quote_id,
        amount,
        &signature,
        ACTION_REFUND,
        MARKER_REFUNDED,
    )?;
    let receiver = ctx.accounts.receiver.key();
    emit_cpi!(Refunded {
        quote_id,
        amount,
        receiver,
    });
    Ok(())
}

pub fn handle_mark_for_refund(
    ctx: Context<MarkForRefund>,
    quote_id: [u8; 32],
    signature: [u8; 65],
) -> Result<()> {
    let accounts = &ctx.accounts;
    let settle_deadline = check_settle_allowed(&accounts.config, &accounts.guard, &quote_id)?;
    let hash = message_hash(
        &accounts.config.key(),
        &accounts.config.domain_salt,
        ACTION_MARK_FOR_REFUND,
        &quote_id,
        &[],
    );
    verify_solver(&accounts.config.solver, &hash, &signature)?;

    let marker = &mut ctx.accounts.marker;
    marker.state = MARKER_MARKED_FOR_REFUND;
    marker.settle_deadline = settle_deadline;

    emit_cpi!(MarkedForRefund { quote_id });
    Ok(())
}

/// Shared checks for every solver-signed action. Returns the settle deadline for the marker.
pub fn check_settle_allowed(config: &Config, guard: &Guard, quote_id: &[u8; 32]) -> Result<u32> {
    require!(!config.paused, VaultError::Paused);
    require_idle(guard)?;
    quote_id::check_settle(quote_id, Clock::get()?.unix_timestamp)
}

fn pay_out(
    accounts: &mut PayOut,
    quote_id: &[u8; 32],
    amount: u64,
    signature: &[u8; 65],
    action: u8,
    marker_state: u8,
) -> Result<()> {
    let settle_deadline = check_settle_allowed(&accounts.config, &accounts.guard, quote_id)?;
    require!(amount > 0, VaultError::ZeroAmount);

    let receiver = accounts.receiver.key();
    require_valid_receiver(&accounts.config, &receiver, &accounts.vault_authority.key())?;
    let hash = message_hash(
        &accounts.config.key(),
        &accounts.config.domain_salt,
        action,
        quote_id,
        &[&amount.to_le_bytes(), receiver.as_ref()],
    );
    verify_solver(&accounts.config.solver, &hash, signature)?;

    transfer_from_vault(
        &accounts.token_program.to_account_info(),
        &accounts.vault_usdc.to_account_info(),
        &accounts.usdc_mint.to_account_info(),
        &accounts.receiver_usdc.to_account_info(),
        &accounts.vault_authority.to_account_info(),
        accounts.config.vault_bump,
        amount,
        accounts.usdc_mint.decimals,
    )?;

    accounts.marker.state = marker_state;
    accounts.marker.settle_deadline = settle_deadline;
    Ok(())
}
