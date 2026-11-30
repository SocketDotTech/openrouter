use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::{
    constants::*,
    error::VaultError,
    events::{
        ConfigUpdated, OwnerAccepted, OwnerProposed, PauseChanged, RebalanceWithdrawn, Rescued,
    },
    state::{Config, Guard},
    utils::{require_idle, transfer_from_vault},
};

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Default, Debug)]
pub struct ConfigUpdate {
    pub solver: Option<[u8; 20]>,
    pub executors: Option<[Pubkey; MAX_EXECUTORS]>,
    pub guardian: Option<Pubkey>,
    pub operator: Option<Pubkey>,
    pub rebalance_destination: Option<Pubkey>,
    pub rent_receiver: Option<Pubkey>,
}

#[derive(Accounts)]
pub struct OwnerOnly<'info> {
    pub owner: Signer<'info>,
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump, has_one = owner @ VaultError::Unauthorized)]
    pub config: Box<Account<'info, Config>>,
}

#[derive(Accounts)]
pub struct AcceptOwner<'info> {
    pub pending_owner: Signer<'info>,
    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.pending_owner == pending_owner.key() @ VaultError::Unauthorized,
    )]
    pub config: Box<Account<'info, Config>>,
}

#[derive(Accounts)]
pub struct Pause<'info> {
    pub authority: Signer<'info>,
    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = authority.key() == config.guardian || authority.key() == config.owner @ VaultError::Unauthorized,
    )]
    pub config: Box<Account<'info, Config>>,
}

#[derive(Accounts)]
pub struct WithdrawForRebalance<'info> {
    pub operator: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = operator @ VaultError::Unauthorized)]
    pub config: Box<Account<'info, Config>>,
    #[account(seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Box<Account<'info, Guard>>,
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
    #[account(mut, address = config.rebalance_destination @ VaultError::InvalidAccount, token::mint = usdc_mint)]
    pub destination: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(address = config.usdc_mint @ VaultError::InvalidAccount)]
    pub usdc_mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct Rescue<'info> {
    pub owner: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = owner @ VaultError::Unauthorized)]
    pub config: Box<Account<'info, Config>>,
    #[account(seeds = [GUARD_SEED], bump = guard.bump)]
    pub guard: Box<Account<'info, Guard>>,
    /// CHECK: vault PDA, signs the transfer.
    #[account(seeds = [VAULT_SEED], bump = config.vault_bump)]
    pub vault_authority: UncheckedAccount<'info>,
    #[account(mut, token::mint = mint, token::authority = vault_authority, token::token_program = token_program)]
    pub from: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(mut, token::mint = mint, token::token_program = token_program)]
    pub to: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
}

pub fn handle_set_config(ctx: Context<OwnerOnly>, update: ConfigUpdate) -> Result<()> {
    let config = &mut ctx.accounts.config;
    if let Some(solver) = update.solver {
        require!(solver != [0u8; 20], VaultError::InvalidConfig);
        config.solver = solver;
    }
    if let Some(executors) = update.executors {
        config.executors = executors;
    }
    if let Some(guardian) = update.guardian {
        config.guardian = guardian;
    }
    if let Some(operator) = update.operator {
        config.operator = operator;
    }
    if let Some(destination) = update.rebalance_destination {
        config.rebalance_destination = destination;
    }
    if let Some(rent_receiver) = update.rent_receiver {
        require!(
            rent_receiver != Pubkey::default(),
            VaultError::InvalidConfig
        );
        config.rent_receiver = rent_receiver;
    }
    emit!(ConfigUpdated { update });
    Ok(())
}

pub fn handle_propose_owner(ctx: Context<OwnerOnly>, new_owner: Pubkey) -> Result<()> {
    ctx.accounts.config.pending_owner = new_owner;
    emit!(OwnerProposed {
        owner: ctx.accounts.config.owner,
        pending_owner: new_owner,
    });
    Ok(())
}

pub fn handle_accept_owner(ctx: Context<AcceptOwner>) -> Result<()> {
    let config = &mut ctx.accounts.config;
    config.owner = config.pending_owner;
    config.pending_owner = Pubkey::default();
    emit!(OwnerAccepted {
        owner: config.owner
    });
    Ok(())
}

pub fn handle_pause(ctx: Context<Pause>, deposits_only: bool) -> Result<()> {
    let config = &mut ctx.accounts.config;
    config.deposits_paused = true;
    if !deposits_only {
        config.paused = true;
    }
    emit!(PauseChanged {
        paused: config.paused,
        deposits_paused: config.deposits_paused,
        by: ctx.accounts.authority.key(),
    });
    Ok(())
}

pub fn handle_unpause(ctx: Context<OwnerOnly>) -> Result<()> {
    let config = &mut ctx.accounts.config;
    config.paused = false;
    config.deposits_paused = false;
    emit!(PauseChanged {
        paused: false,
        deposits_paused: false,
        by: ctx.accounts.owner.key(),
    });
    Ok(())
}

pub fn handle_withdraw_for_rebalance(
    ctx: Context<WithdrawForRebalance>,
    amount: u64,
) -> Result<()> {
    require!(!ctx.accounts.config.paused, VaultError::Paused);
    require_idle(&ctx.accounts.guard)?;
    require!(amount > 0, VaultError::ZeroAmount);
    emit!(RebalanceWithdrawn {
        amount,
        destination: ctx.accounts.destination.key(),
    });
    transfer_from_vault(
        &ctx.accounts.token_program.to_account_info(),
        &ctx.accounts.vault_usdc.to_account_info(),
        &ctx.accounts.usdc_mint.to_account_info(),
        &ctx.accounts.destination.to_account_info(),
        &ctx.accounts.vault_authority.to_account_info(),
        ctx.accounts.config.vault_bump,
        amount,
        ctx.accounts.usdc_mint.decimals,
    )
}

pub fn handle_rescue(ctx: Context<Rescue>, amount: u64) -> Result<()> {
    require_idle(&ctx.accounts.guard)?;
    require!(amount > 0, VaultError::ZeroAmount);
    emit!(Rescued {
        mint: ctx.accounts.mint.key(),
        from: ctx.accounts.from.key(),
        to: ctx.accounts.to.key(),
        amount,
    });
    transfer_from_vault(
        &ctx.accounts.token_program.to_account_info(),
        &ctx.accounts.from.to_account_info(),
        &ctx.accounts.mint.to_account_info(),
        &ctx.accounts.to.to_account_info(),
        &ctx.accounts.vault_authority.to_account_info(),
        ctx.accounts.config.vault_bump,
        amount,
        ctx.accounts.mint.decimals,
    )
}
