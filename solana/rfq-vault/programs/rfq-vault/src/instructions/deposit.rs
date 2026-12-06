use anchor_lang::prelude::*;
use anchor_spl::token_interface::{self, Mint, TokenAccount, TokenInterface, TransferChecked};

use crate::{
    constants::*,
    error::VaultError,
    events::Deposited,
    quote_id,
    state::{Config, Guard},
    utils::require_idle,
};

#[event_cpi]
#[derive(Accounts)]
pub struct Deposit<'info> {
    pub depositor: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Box<Account<'info, Config>>,
    #[account(seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    #[account(mut, token::mint = usdc_mint, token::authority = depositor)]
    pub depositor_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    /// CHECK: vault PDA, only used to derive the vault token account.
    #[account(seeds = [VAULT_SEED], bump = config.vault_bump)]
    pub vault_authority: UncheckedAccount<'info>,
    #[account(
        mut,
        associated_token::mint = usdc_mint,
        associated_token::authority = vault_authority,
        associated_token::token_program = token_program,
    )]
    pub vault_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    /// The integrator's fee-taker USDC account. Required when `fee_amount > 0`.
    #[account(mut, token::mint = usdc_mint)]
    pub fee_receiver_usdc: Option<Box<InterfaceAccount<'info, TokenAccount>>>,
    #[account(address = config.usdc_mint @ VaultError::InvalidAccount)]
    pub usdc_mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
}

pub fn handle_deposit(
    ctx: Context<Deposit>,
    quote_id: [u8; 32],
    amount: u64,
    fee_amount: u64,
) -> Result<()> {
    let config = &ctx.accounts.config;
    require!(!config.paused, VaultError::Paused);
    require!(!config.deposits_paused, VaultError::DepositsPaused);
    require_idle(&ctx.accounts.guard)?;
    quote_id::check_deposit(&quote_id, Clock::get()?.unix_timestamp)?;
    require!(amount > 0, VaultError::ZeroAmount);

    transfer_from_depositor(
        ctx.accounts,
        ctx.accounts.vault_usdc.to_account_info(),
        amount,
    )?;

    let mut fee_receiver = Pubkey::default();
    if fee_amount > 0 {
        let fee_account = ctx
            .accounts
            .fee_receiver_usdc
            .as_ref()
            .ok_or(VaultError::MissingFeeReceiver)?;
        fee_receiver = fee_account.key();
        transfer_from_depositor(ctx.accounts, fee_account.to_account_info(), fee_amount)?;
    }

    emit_cpi!(Deposited {
        quote_id,
        amount,
        depositor: ctx.accounts.depositor.key(),
        fee_amount,
        fee_receiver,
        swapped: false,
    });
    Ok(())
}

fn transfer_from_depositor<'info>(
    accounts: &Deposit<'info>,
    to: AccountInfo<'info>,
    amount: u64,
) -> Result<()> {
    token_interface::transfer_checked(
        CpiContext::new(
            accounts.token_program.key(),
            TransferChecked {
                from: accounts.depositor_usdc.to_account_info(),
                mint: accounts.usdc_mint.to_account_info(),
                to,
                authority: accounts.depositor.to_account_info(),
            },
        ),
        amount,
        accounts.usdc_mint.decimals,
    )
}
