use anchor_lang::{prelude::*, solana_program::system_program, Discriminator};

use crate::{
    constants::*,
    error::VaultError,
    quote_id::can_close,
    state::{Config, QuoteMarker},
};

/// Closes fulfilled and refunded markers more than a day past their settle deadline and sends the
/// rent to `config.rent_receiver`. Markers are passed as remaining accounts. Anyone may call it:
/// after the deadline no signed action for the quote can succeed, so closing cannot reopen it.
/// "Marked for refund" markers are never closed, so the destination state stays readable for
/// refunds on the origin chain.
#[derive(Accounts)]
pub struct CloseMarkers<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    /// CHECK: checked against the config.
    #[account(mut, address = config.rent_receiver @ VaultError::InvalidAccount)]
    pub rent_receiver: UncheckedAccount<'info>,
}

pub fn handle_close_markers<'info>(ctx: Context<'info, CloseMarkers<'info>>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let rent_receiver = ctx.accounts.rent_receiver.to_account_info();

    for marker in ctx.remaining_accounts {
        require_keys_eq!(*marker.owner, crate::ID, VaultError::InvalidAccount);
        require!(marker.is_writable, VaultError::InvalidAccount);
        {
            let data = marker.try_borrow_data()?;
            require!(
                data.len() >= 8 && data[..8] == *QuoteMarker::DISCRIMINATOR,
                VaultError::InvalidAccount
            );
            let state = QuoteMarker::try_deserialize(&mut &data[..])?;
            require!(
                state.state != MARKER_MARKED_FOR_REFUND,
                VaultError::MarkerNotClosable
            );
            require!(
                can_close(state.settle_deadline, now),
                VaultError::MarkerNotClosable
            );
        }

        let lamports = marker.lamports();
        **rent_receiver.try_borrow_mut_lamports()? = rent_receiver
            .lamports()
            .checked_add(lamports)
            .ok_or(VaultError::Overflow)?;
        **marker.try_borrow_mut_lamports()? = 0;
        marker.resize(0)?;
        marker.assign(&system_program::ID);
    }
    Ok(())
}
