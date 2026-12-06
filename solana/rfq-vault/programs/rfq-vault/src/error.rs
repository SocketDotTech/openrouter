use anchor_lang::prelude::*;

#[error_code]
pub enum VaultError {
    #[msg("Caller is not allowed to perform this action")]
    Unauthorized,
    #[msg("Vault is paused")]
    Paused,
    #[msg("Deposits are paused")]
    DepositsPaused,
    #[msg("A swap is in progress")]
    SwapInProgress,
    #[msg("No matching swap is in progress")]
    NoSwapInProgress,
    #[msg("Unsupported quoteId version")]
    InvalidQuoteIdVersion,
    #[msg("Deposit deadline has passed")]
    DepositDeadlinePassed,
    #[msg("Settle deadline has passed")]
    SettleDeadlinePassed,
    #[msg("Settle deadline is too far in the future")]
    SettleDeadlineTooFar,
    #[msg("Invalid solver signature")]
    InvalidSignature,
    #[msg("Matching end instruction not found later in the transaction")]
    MissingEndInstruction,
    #[msg("Amount must be greater than zero")]
    ZeroAmount,
    #[msg("Swap output is below the minimum")]
    InsufficientOutput,
    #[msg("Fee receiver account is required when a fee is charged")]
    MissingFeeReceiver,
    #[msg("Invalid account")]
    InvalidAccount,
    #[msg("Marker cannot be closed yet")]
    MarkerNotClosable,
    #[msg("Arithmetic overflow")]
    Overflow,
    #[msg("Receiver cannot be the vault or an executor")]
    InvalidReceiver,
    #[msg("Invalid configuration value")]
    InvalidConfig,
}
