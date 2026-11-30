use anchor_lang::{prelude::*, Discriminator};
use anchor_spl::token_interface::{TokenAccount, TokenInterface};

use crate::{
    constants::*,
    error::VaultError,
    events::Deposited,
    instruction::EndSwapDeposit as EndSwapDepositIx,
    quote_id,
    state::{Config, Guard},
    utils::{require_idle, require_later_end, require_top_level},
};

/// First instruction of a swap deposit: `begin` → 0x swap (output to the vault USDC account) → `end`.
#[derive(Accounts)]
pub struct BeginSwapDeposit<'info> {
    pub depositor: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    /// CHECK: vault PDA, only used to derive the vault token account.
    #[account(seeds = [VAULT_SEED], bump = config.vault_bump)]
    pub vault_authority: UncheckedAccount<'info>,
    #[account(
        associated_token::mint = config.usdc_mint,
        associated_token::authority = vault_authority,
        associated_token::token_program = token_program,
    )]
    pub vault_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    pub token_program: Interface<'info, TokenInterface>,
    /// CHECK: instructions sysvar, checked by address.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct EndSwapDeposit<'info> {
    #[account(mut, seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    #[account(address = guard.watched @ VaultError::InvalidAccount)]
    pub vault_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
}

pub fn handle_begin_swap_deposit(
    ctx: Context<BeginSwapDeposit>,
    quote_id: [u8; 32],
    min_amount: u64,
) -> Result<()> {
    let config = &ctx.accounts.config;
    require!(!config.paused, VaultError::Paused);
    require!(!config.deposits_paused, VaultError::DepositsPaused);
    require_idle(&ctx.accounts.guard)?;
    quote_id::check_deposit(&quote_id, Clock::get()?.unix_timestamp)?;
    require!(min_amount > 0, VaultError::ZeroAmount);
    require_later_end(
        &ctx.accounts.instructions.to_account_info(),
        EndSwapDepositIx::DISCRIMINATOR,
        &quote_id,
    )?;

    let guard = &mut ctx.accounts.guard;
    guard.state = GUARD_SWAP_DEPOSIT;
    guard.quote_id = quote_id;
    guard.watched = ctx.accounts.vault_usdc.key();
    guard.balance_before = ctx.accounts.vault_usdc.amount;
    guard.min_amount = min_amount;
    guard.native = false;
    guard.party = ctx.accounts.depositor.key();
    guard.mint = config.usdc_mint;
    Ok(())
}

pub fn handle_end_swap_deposit(ctx: Context<EndSwapDeposit>, quote_id: [u8; 32]) -> Result<()> {
    require_top_level()?;
    let guard = &mut ctx.accounts.guard;
    require!(
        guard.state == GUARD_SWAP_DEPOSIT && guard.quote_id == quote_id,
        VaultError::NoSwapInProgress
    );
    let deposited = ctx
        .accounts
        .vault_usdc
        .amount
        .checked_sub(guard.balance_before)
        .ok_or(VaultError::InsufficientOutput)?;
    require!(
        deposited >= guard.min_amount,
        VaultError::InsufficientOutput
    );

    let depositor = guard.party;
    guard.state = GUARD_IDLE;

    emit_cpi!(Deposited {
        quote_id,
        amount: deposited,
        depositor,
        fee_amount: 0,
        fee_receiver: Pubkey::default(),
        swapped: true,
    });
    Ok(())
}
