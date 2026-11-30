use anchor_lang::{prelude::*, solana_program::instruction::get_stack_height};
use anchor_spl::token_interface::{self, TransferChecked};
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

use crate::{
    constants::*,
    error::VaultError,
    state::{Config, Guard},
};

const TOP_LEVEL_STACK_HEIGHT: usize = 1;

/// A payout to the vault itself or to an executor would let a signature move funds without
/// paying anyone (and lets a swap fulfil to an executor pass without a swap).
pub fn require_valid_receiver(
    config: &Config,
    receiver: &Pubkey,
    vault_authority: &Pubkey,
) -> Result<()> {
    require!(
        receiver != vault_authority && !config.is_executor(receiver),
        VaultError::InvalidReceiver
    );
    Ok(())
}

pub fn require_idle(guard: &Guard) -> Result<()> {
    require!(guard.state == GUARD_IDLE, VaultError::SwapInProgress);
    Ok(())
}

/// Swap begin/end must be top-level, and the end instruction for the same quote must come later in
/// the same transaction, so a begin can never leave funds or the guard dangling.
pub fn require_later_end(
    instructions: &AccountInfo,
    end_discriminator: &[u8],
    quote_id: &[u8; 32],
) -> Result<()> {
    require_top_level()?;
    let current = load_current_index_checked(instructions)? as usize;
    let mut index = current + 1;
    while let Ok(ix) = load_instruction_at_checked(index, instructions) {
        if ix.program_id == crate::ID
            && ix.data.len() >= 40
            && ix.data[..8] == *end_discriminator
            && ix.data[8..40] == quote_id[..]
        {
            return Ok(());
        }
        index += 1;
    }
    err!(VaultError::MissingEndInstruction)
}

pub fn require_top_level() -> Result<()> {
    require!(
        get_stack_height() == TOP_LEVEL_STACK_HEIGHT,
        VaultError::Unauthorized
    );
    Ok(())
}

/// Reads the amount of an SPL Token or Token-2022 account, checking its mint and owner.
/// A token account that does not exist yet reads as zero.
pub fn token_amount(account: &AccountInfo, mint: &Pubkey, owner: &Pubkey) -> Result<u64> {
    if account.data_is_empty() {
        return Ok(0);
    }
    require!(
        *account.owner == anchor_spl::token::ID || *account.owner == anchor_spl::token_2022::ID,
        VaultError::InvalidAccount
    );
    let data = account.try_borrow_data()?;
    require!(data.len() >= 72, VaultError::InvalidAccount);
    require!(data[..32] == mint.to_bytes(), VaultError::InvalidAccount);
    require!(data[32..64] == owner.to_bytes(), VaultError::InvalidAccount);
    Ok(u64::from_le_bytes(data[64..72].try_into().unwrap()))
}

#[allow(clippy::too_many_arguments)]
pub fn transfer_from_vault<'info>(
    token_program: &AccountInfo<'info>,
    from: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    vault_authority: &AccountInfo<'info>,
    vault_bump: u8,
    amount: u64,
    decimals: u8,
) -> Result<()> {
    let seeds: &[&[u8]] = &[VAULT_SEED, &[vault_bump]];
    token_interface::transfer_checked(
        CpiContext::new_with_signer(
            token_program.key(),
            TransferChecked {
                from: from.clone(),
                mint: mint.clone(),
                to: to.clone(),
                authority: vault_authority.clone(),
            },
            &[seeds],
        ),
        amount,
        decimals,
    )
}
