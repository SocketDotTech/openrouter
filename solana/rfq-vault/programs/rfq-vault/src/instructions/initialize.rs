use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token_interface::{Mint, TokenAccount, TokenInterface},
};

use crate::{
    constants::*,
    error::VaultError,
    program::RfqVault,
    state::{Config, Guard},
};

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct InitializeParams {
    pub solver: [u8; 20],
    pub domain_salt: [u8; 32],
    pub executors: [Pubkey; MAX_EXECUTORS],
    pub guardian: Pubkey,
    pub operator: Pubkey,
    pub rebalance_destination: Pubkey,
    pub rent_receiver: Pubkey,
}

/// Only the program's upgrade authority can initialize, so nobody can front-run the deployment
/// with their own config.
#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(init, payer = owner, space = 8 + Config::INIT_SPACE, seeds = [CONFIG_SEED], bump)]
    pub config: Box<Account<'info, Config>>,
    #[account(init, payer = owner, space = 8 + Guard::INIT_SPACE, seeds = [GUARD_SEED], bump)]
    pub guard: Account<'info, Guard>,
    /// CHECK: PDA that owns the vault token accounts; holds no data.
    #[account(seeds = [VAULT_SEED], bump)]
    pub vault_authority: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = owner,
        associated_token::mint = usdc_mint,
        associated_token::authority = vault_authority,
        associated_token::token_program = token_program,
    )]
    pub vault_usdc: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(mint::token_program = token_program)]
    pub usdc_mint: Box<InterfaceAccount<'info, Mint>>,
    #[account(constraint = program.programdata_address()? == Some(program_data.key()) @ VaultError::Unauthorized)]
    pub program: Program<'info, RfqVault>,
    #[account(constraint = program_data.upgrade_authority_address == Some(owner.key()) @ VaultError::Unauthorized)]
    pub program_data: Account<'info, ProgramData>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_initialize(ctx: Context<Initialize>, params: InitializeParams) -> Result<()> {
    require!(params.solver != [0u8; 20], VaultError::InvalidConfig);
    require!(params.domain_salt != [0u8; 32], VaultError::InvalidConfig);
    require!(
        params.rent_receiver != Pubkey::default(),
        VaultError::InvalidConfig
    );
    let config = &mut ctx.accounts.config;
    config.owner = ctx.accounts.owner.key();
    config.pending_owner = Pubkey::default();
    config.solver = params.solver;
    config.domain_salt = params.domain_salt;
    config.executors = params.executors;
    config.guardian = params.guardian;
    config.operator = params.operator;
    config.rebalance_destination = params.rebalance_destination;
    config.rent_receiver = params.rent_receiver;
    config.usdc_mint = ctx.accounts.usdc_mint.key();
    config.paused = false;
    config.deposits_paused = false;
    config.bump = ctx.bumps.config;
    config.vault_bump = ctx.bumps.vault_authority;

    let guard = &mut ctx.accounts.guard;
    guard.state = GUARD_IDLE;
    guard.bump = ctx.bumps.guard;
    Ok(())
}
