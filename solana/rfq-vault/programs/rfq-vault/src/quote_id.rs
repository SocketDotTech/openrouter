use anchor_lang::prelude::*;

use crate::{constants::*, error::VaultError};

/// Deadlines carried inside a quoteId. They are part of every signed message, so they are fixed
/// when the quote is created and nothing on-chain or off-chain can extend them.
pub struct QuoteDeadlines {
    pub deposit_deadline: u32,
    pub settle_deadline: u32,
}

pub fn parse(quote_id: &[u8; 32]) -> Result<QuoteDeadlines> {
    require!(
        quote_id[0] == QUOTE_ID_VERSION,
        VaultError::InvalidQuoteIdVersion
    );
    Ok(QuoteDeadlines {
        deposit_deadline: u32::from_be_bytes([quote_id[1], quote_id[2], quote_id[3], quote_id[4]]),
        settle_deadline: u32::from_be_bytes([quote_id[5], quote_id[6], quote_id[7], quote_id[8]]),
    })
}

pub fn can_settle(settle_deadline: u32, now: i64) -> bool {
    now <= i64::from(settle_deadline)
}

pub fn can_close(settle_deadline: u32, now: i64) -> bool {
    now > i64::from(settle_deadline) + CLOSE_MARGIN_SECONDS
}

/// Checks a signed action (fulfil, swap fulfil, mark for refund, refund) and returns the settle
/// deadline to store in the marker.
pub fn check_settle(quote_id: &[u8; 32], now: i64) -> Result<u32> {
    let settle_deadline = parse(quote_id)?.settle_deadline;
    require!(
        can_settle(settle_deadline, now),
        VaultError::SettleDeadlinePassed
    );
    require!(
        i64::from(settle_deadline) <= now + MAX_SETTLE_AHEAD_SECONDS,
        VaultError::SettleDeadlineTooFar
    );
    Ok(settle_deadline)
}

pub fn check_deposit(quote_id: &[u8; 32], now: i64) -> Result<()> {
    let deposit_deadline = parse(quote_id)?.deposit_deadline;
    require!(
        now <= i64::from(deposit_deadline),
        VaultError::DepositDeadlinePassed
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The invariant the whole replay design rests on: for any quote and any time, a signed action
    /// being allowed and its marker being closable are never both true. Any change to the deadline
    /// logic that breaks this fails the build.
    #[test]
    fn settle_and_close_never_overlap() {
        let deadlines = [
            0u32,
            1,
            86_399,
            86_400,
            1_700_000_000,
            u32::MAX - 1,
            u32::MAX,
        ];
        for &deadline in &deadlines {
            let d = i64::from(deadline);
            let mut times = vec![i64::MIN / 2, -1, 0, 1, i64::MAX / 2];
            for offset in -3..=3 {
                times.push(d + offset);
                times.push(d + CLOSE_MARGIN_SECONDS + offset);
            }
            for now in times {
                assert!(
                    !(can_settle(deadline, now) && can_close(deadline, now)),
                    "overlap at deadline={deadline} now={now}"
                );
            }
        }
    }

    #[test]
    fn closing_needs_the_full_margin() {
        assert!(!can_close(1_000, 1_000 + CLOSE_MARGIN_SECONDS));
        assert!(can_close(1_000, 1_001 + CLOSE_MARGIN_SECONDS));
        assert!(can_settle(1_000, 1_000));
        assert!(!can_settle(1_000, 1_001));
    }

    #[test]
    fn parses_layout_and_rejects_other_versions() {
        let mut id = [0u8; 32];
        id[0] = QUOTE_ID_VERSION;
        id[1..5].copy_from_slice(&100u32.to_be_bytes());
        id[5..9].copy_from_slice(&200u32.to_be_bytes());
        let parsed = parse(&id).unwrap();
        assert_eq!(parsed.deposit_deadline, 100);
        assert_eq!(parsed.settle_deadline, 200);
        id[0] = 2;
        assert!(parse(&id).is_err());
    }

    #[test]
    fn rejects_far_future_settle_deadline() {
        let mut id = [0u8; 32];
        id[0] = QUOTE_ID_VERSION;
        let now = 1_000_000i64;
        id[5..9].copy_from_slice(&((now + MAX_SETTLE_AHEAD_SECONDS + 1) as u32).to_be_bytes());
        assert!(check_settle(&id, now).is_err());
        id[5..9].copy_from_slice(&((now + MAX_SETTLE_AHEAD_SECONDS) as u32).to_be_bytes());
        assert!(check_settle(&id, now).is_ok());
    }
}
