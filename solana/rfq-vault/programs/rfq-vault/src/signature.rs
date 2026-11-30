use anchor_lang::prelude::*;
use solana_keccak_hasher::hashv;
use solana_secp256k1_recover::secp256k1_recover;

use crate::{constants::DOMAIN, error::VaultError};

/// Upper bound for `s`: half the secp256k1 group order. Rejecting larger values leaves exactly one
/// valid signature per message.
const SECP256K1_HALF_ORDER: [u8; 32] = [
    0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0x5d, 0x57, 0x6e, 0x73, 0x57, 0xa4, 0x50, 0x1d, 0xdf, 0xe9, 0x2f, 0x46, 0x68, 0x1b, 0x20, 0xa0,
];

/// keccak256(DOMAIN ‖ program_id ‖ config ‖ domain_salt ‖ action ‖ quote_id ‖ fields…)
///
/// `domain_salt` is fixed per deployment at initialize, so a signature made for one cluster's
/// deployment (devnet, testnet) never verifies on another, even with the same program id and key.
pub fn message_hash(
    config: &Pubkey,
    domain_salt: &[u8; 32],
    action: u8,
    quote_id: &[u8; 32],
    fields: &[&[u8]],
) -> [u8; 32] {
    let action = [action];
    let mut parts: Vec<&[u8]> = vec![
        DOMAIN,
        crate::ID.as_ref(),
        config.as_ref(),
        domain_salt,
        &action,
        quote_id,
    ];
    parts.extend_from_slice(fields);
    hashv(&parts).to_bytes()
}

/// Verifies an EIP-191 personal-sign signature (r ‖ s ‖ v) from the solver's Ethereum address.
pub fn verify_solver(solver: &[u8; 20], hash: &[u8; 32], signature: &[u8; 65]) -> Result<()> {
    let digest = hashv(&[b"\x19Ethereum Signed Message:\n32", hash]).to_bytes();
    let v = signature[64];
    let recovery_id = if v >= 27 { v - 27 } else { v };
    require!(recovery_id <= 1, VaultError::InvalidSignature);
    require!(
        signature[32..64] <= SECP256K1_HALF_ORDER[..],
        VaultError::InvalidSignature
    );
    let pubkey = secp256k1_recover(&digest, recovery_id, &signature[..64])
        .map_err(|_| error!(VaultError::InvalidSignature))?;
    let address = hashv(&[&pubkey.to_bytes()]).to_bytes();
    require!(address[12..] == solver[..], VaultError::InvalidSignature);
    Ok(())
}
