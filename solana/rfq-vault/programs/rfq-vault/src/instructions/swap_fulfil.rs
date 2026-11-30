use anchor_lang::{prelude::*, Discriminator};
use anchor_spl::{
    associated_token::{get_associated_token_address_with_program_id, AssociatedToken},
    token_interface::{Mint, TokenAccount, TokenInterface},
};

use crate::{
    constants::*,
    error::VaultError,
    events::SwapFulfilled,
    instruction::EndSwapFulfil as EndSwapFulfilIx,
    instructions::settle::check_settle_allowed,
    signature::{message_hash, verify_solver},
    state::{Config, Guard, QuoteMarker},
    utils::{
        require_later_end, require_top_level, require_valid_receiver, token_amount,
        transfer_from_vault,
    },
};

/// First instruction of a swap fulfil: `begin` → 0x swap (taker = executor, recipient = receiver)
/// → `end`. `begin` moves the signed USDC amount to the executor; `end` requires the receiver to
/// have gained at least `min_output` of the output token.
#[derive(Accounts)]
#[instruction(quote_id: [u8; 32])]
pub struct BeginSwapFulfil<'info> {
    #[account(mut)]
    pub executor: Signer<'info>,
    #[account(
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.is_executor(&executor.key()) @ VaultError::Unauthorized,
    )]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    #[account(
        init,
        payer = executor,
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
    #[account(
        init_if_needed,
        payer = executor,
        associated_token::mint = usdc_mint,
        associated_token::authority = executor,
        associated_token::token_program = token_program,
    )]
    pub executor_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    /// CHECK: receiver wallet; covered by the solver signature.
    pub receiver: UncheckedAccount<'info>,
    /// CHECK: the receiver wallet for native SOL, otherwise the receiver's associated token account
    /// for the output mint. Checked in the handler; it may not exist yet.
    pub receiver_output: UncheckedAccount<'info>,
    /// CHECK: output mint account, checked against the signed mint in the handler. Pass the system
    /// program for native SOL.
    pub output_mint: UncheckedAccount<'info>,
    /// CHECK: token program that owns the output mint; checked in the handler.
    pub output_token_program: UncheckedAccount<'info>,
    #[account(address = config.usdc_mint @ VaultError::InvalidAccount)]
    pub usdc_mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: instructions sysvar, checked by address.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct EndSwapFulfil<'info> {
    #[account(mut, seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Account<'info, Guard>,
    /// CHECK: must be the account recorded by `begin`.
    #[account(address = guard.watched @ VaultError::InvalidAccount)]
    pub receiver_output: UncheckedAccount<'info>,
}

pub fn handle_begin_swap_fulfil(
    ctx: Context<BeginSwapFulfil>,
    quote_id: [u8; 32],
    usdc_amount: u64,
    output_mint: Pubkey,
    min_output: u64,
    signature: [u8; 65],
) -> Result<()> {
    let accounts = ctx.accounts;
    let settle_deadline = check_settle_allowed(&accounts.config, &accounts.guard, &quote_id)?;
    require!(usdc_amount > 0 && min_output > 0, VaultError::ZeroAmount);

    let receiver = accounts.receiver.key();
    require_valid_receiver(&accounts.config, &receiver, &accounts.vault_authority.key())?;
    let hash = message_hash(
        &accounts.config.key(),
        &accounts.config.domain_salt,
        ACTION_SWAP_FULFIL,
        &quote_id,
        &[
            &usdc_amount.to_le_bytes(),
            output_mint.as_ref(),
            &min_output.to_le_bytes(),
            receiver.as_ref(),
        ],
    );
    verify_solver(&accounts.config.solver, &hash, &signature)?;
    require_later_end(
        &accounts.instructions.to_account_info(),
        EndSwapFulfilIx::DISCRIMINATOR,
        &quote_id,
    )?;

    let native = output_mint == NATIVE_SOL;
    let balance_before = if native {
        require_keys_eq!(
            accounts.receiver_output.key(),
            receiver,
            VaultError::InvalidAccount
        );
        accounts.receiver_output.lamports()
    } else {
        let token_program = accounts.output_token_program.key();
        require!(
            token_program == anchor_spl::token::ID || token_program == anchor_spl::token_2022::ID,
            VaultError::InvalidAccount
        );
        require_keys_eq!(
            accounts.output_mint.key(),
            output_mint,
            VaultError::InvalidAccount
        );
        require_keys_eq!(
            *accounts.output_mint.owner,
            token_program,
            VaultError::InvalidAccount
        );
        let expected =
            get_associated_token_address_with_program_id(&receiver, &output_mint, &token_program);
        require_keys_eq!(
            accounts.receiver_output.key(),
            expected,
            VaultError::InvalidAccount
        );
        token_amount(
            &accounts.receiver_output.to_account_info(),
            &output_mint,
            &receiver,
        )?
    };

    accounts.marker.state = MARKER_FULFILLED;
    accounts.marker.settle_deadline = settle_deadline;

    let guard = &mut accounts.guard;
    guard.state = GUARD_SWAP_FULFIL;
    guard.quote_id = quote_id;
    guard.watched = accounts.receiver_output.key();
    guard.balance_before = balance_before;
    guard.min_amount = min_output;
    guard.native = native;
    guard.party = receiver;
    guard.mint = output_mint;
    guard.usdc_amount = usdc_amount;
    guard.executor = accounts.executor.key();

    transfer_from_vault(
        &accounts.token_program.to_account_info(),
        &accounts.vault_usdc.to_account_info(),
        &accounts.usdc_mint.to_account_info(),
        &accounts.executor_usdc.to_account_info(),
        &accounts.vault_authority.to_account_info(),
        accounts.config.vault_bump,
        usdc_amount,
        accounts.usdc_mint.decimals,
    )
}

pub fn handle_end_swap_fulfil(ctx: Context<EndSwapFulfil>, quote_id: [u8; 32]) -> Result<()> {
    require_top_level()?;
    let guard = &mut ctx.accounts.guard;
    require!(
        guard.state == GUARD_SWAP_FULFIL && guard.quote_id == quote_id,
        VaultError::NoSwapInProgress
    );
    let output = &ctx.accounts.receiver_output;
    let balance_after = if guard.native {
        output.lamports()
    } else {
        token_amount(&output.to_account_info(), &guard.mint, &guard.party)?
    };
    let received = balance_after
        .checked_sub(guard.balance_before)
        .ok_or(VaultError::InsufficientOutput)?;
    require!(received >= guard.min_amount, VaultError::InsufficientOutput);

    let event = SwapFulfilled {
        quote_id,
        usdc_amount: guard.usdc_amount,
        executor: guard.executor,
        mint: guard.mint,
        amount: received,
        receiver: guard.party,
    };
    guard.state = GUARD_IDLE;

    emit_cpi!(event);
    Ok(())
}
