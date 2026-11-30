use {
    anchor_lang::{
        prelude::{Clock, Pubkey},
        solana_program::{
            instruction::{AccountMeta, Instruction},
            program_option::COption,
            program_pack::Pack,
            system_instruction, system_program,
        },
        AccountDeserialize, InstructionData, ToAccountMetas,
    },
    anchor_spl::{
        associated_token::{self, get_associated_token_address_with_program_id},
        token::{
            spl_token::{
                self,
                state::{Account as TokenState, AccountState, Mint as MintState},
            },
            ID as TOKEN_PROGRAM_ID,
        },
    },
    k256::ecdsa::SigningKey,
    litesvm::LiteSVM,
    rfq_vault::{
        constants::*, signature::message_hash, state::QuoteMarker, ConfigUpdate, InitializeParams,
    },
    solana_keypair::Keypair,
    solana_message::{Message, VersionedMessage},
    solana_signer::Signer,
    solana_transaction::versioned::VersionedTransaction,
};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const USDC_DECIMALS: u8 = 6;
const DOMAIN_SALT: [u8; 32] = [3u8; 32];

struct Env {
    svm: LiteSVM,
    owner: Keypair,
    executor: Keypair,
    guardian: Keypair,
    operator: Keypair,
    solver: SigningKey,
    usdc: Pubkey,
    output_mint: Pubkey,
    rebalance_destination: Pubkey,
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &rfq_vault::ID).0
}

fn config() -> Pubkey {
    pda(&[CONFIG_SEED])
}
fn guard() -> Pubkey {
    pda(&[GUARD_SEED])
}
fn vault_authority() -> Pubkey {
    pda(&[VAULT_SEED])
}
fn event_authority() -> Pubkey {
    pda(&[b"__event_authority"])
}
fn marker(quote_id: &[u8; 32]) -> Pubkey {
    pda(&[QUOTE_SEED, quote_id])
}
fn ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    get_associated_token_address_with_program_id(owner, mint, &TOKEN_PROGRAM_ID)
}
fn vault_usdc(env: &Env) -> Pubkey {
    ata(&vault_authority(), &env.usdc)
}

fn quote_id(deposit_deadline: i64, settle_deadline: i64, salt: u8) -> [u8; 32] {
    let mut id = [salt; 32];
    id[0] = QUOTE_ID_VERSION;
    id[1..5].copy_from_slice(&(deposit_deadline as u32).to_be_bytes());
    id[5..9].copy_from_slice(&(settle_deadline as u32).to_be_bytes());
    id
}

fn fresh_quote(salt: u8) -> [u8; 32] {
    quote_id(NOW + 15 * 60, NOW + 7 * DAY, salt)
}

fn eth_address(key: &SigningKey) -> [u8; 20] {
    let point = key.verifying_key().to_encoded_point(false);
    let hash = solana_keccak_hasher::hash(&point.as_bytes()[1..]).to_bytes();
    hash[12..].try_into().unwrap()
}

fn sign(key: &SigningKey, action: u8, quote_id: &[u8; 32], fields: &[&[u8]]) -> [u8; 65] {
    let hash = message_hash(&config(), &DOMAIN_SALT, action, quote_id, fields);
    let digest =
        solana_keccak_hasher::hashv(&[b"\x19Ethereum Signed Message:\n32", &hash]).to_bytes();
    let (signature, recovery_id) = key.sign_prehash_recoverable(&digest).unwrap();
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&signature.to_bytes());
    out[64] = 27 + recovery_id.to_byte();
    out
}

fn set_clock(svm: &mut LiteSVM, unix_timestamp: i64) {
    let mut clock: Clock = svm.get_sysvar();
    clock.unix_timestamp = unix_timestamp;
    svm.set_sysvar(&clock);
}

fn set_mint(svm: &mut LiteSVM, mint: &Pubkey, authority: &Pubkey) {
    let mut data = vec![0u8; MintState::LEN];
    MintState::pack(
        MintState {
            mint_authority: COption::Some(*authority),
            supply: u64::MAX / 2,
            decimals: USDC_DECIMALS,
            is_initialized: true,
            freeze_authority: COption::None,
        },
        &mut data,
    )
    .unwrap();
    set_raw(svm, mint, data, TOKEN_PROGRAM_ID);
}

fn set_token_account(
    svm: &mut LiteSVM,
    address: &Pubkey,
    mint: &Pubkey,
    owner: &Pubkey,
    amount: u64,
) {
    let mut data = vec![0u8; TokenState::LEN];
    TokenState::pack(
        TokenState {
            mint: *mint,
            owner: *owner,
            amount,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        },
        &mut data,
    )
    .unwrap();
    set_raw(svm, address, data, TOKEN_PROGRAM_ID);
}

fn set_raw(svm: &mut LiteSVM, address: &Pubkey, data: Vec<u8>, owner: Pubkey) {
    let lamports = svm.minimum_balance_for_rent_exemption(data.len());
    svm.set_account(
        *address,
        solana_account::Account {
            lamports,
            data,
            owner,
            executable: false,
            rent_epoch: 0,
        },
    )
    .unwrap();
}

fn token_balance(svm: &LiteSVM, address: &Pubkey) -> u64 {
    svm.get_account(address)
        .map(|account| TokenState::unpack(&account.data).unwrap().amount)
        .unwrap_or(0)
}

fn send(
    svm: &mut LiteSVM,
    ixs: &[Instruction],
    payer: &Keypair,
    signers: &[&Keypair],
) -> Result<(), String> {
    svm.expire_blockhash();
    let message = Message::new_with_blockhash(ixs, Some(&payer.pubkey()), &svm.latest_blockhash());
    let mut all: Vec<&Keypair> = vec![payer];
    all.extend_from_slice(signers);
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(message), &all).unwrap();
    svm.send_transaction(tx)
        .map(|_| ())
        .map_err(|e| format!("{:?}", e.meta.logs))
}

fn ix(data: Vec<u8>, accounts: Vec<AccountMeta>) -> Instruction {
    Instruction {
        program_id: rfq_vault::ID,
        accounts,
        data,
    }
}

/// Points the program's upgrade authority at `owner`, as a real deployment would have it.
fn set_upgrade_authority(svm: &mut LiteSVM, owner: &Pubkey) {
    let program_data = Pubkey::find_program_address(
        &[rfq_vault::ID.as_ref()],
        &anchor_lang::solana_program::bpf_loader_upgradeable::ID,
    )
    .0;
    let mut account = svm.get_account(&program_data).unwrap();
    account.data[12] = 1;
    account.data[13..45].copy_from_slice(owner.as_ref());
    svm.set_account(program_data, account).unwrap();
}

fn program_data() -> Pubkey {
    Pubkey::find_program_address(
        &[rfq_vault::ID.as_ref()],
        &anchor_lang::solana_program::bpf_loader_upgradeable::ID,
    )
    .0
}

fn initialize_ix(env: &Env, owner: &Pubkey) -> Instruction {
    let mut executors = [Pubkey::default(); MAX_EXECUTORS];
    executors[0] = env.executor.pubkey();
    ix(
        rfq_vault::instruction::Initialize {
            params: InitializeParams {
                solver: eth_address(&env.solver),
                domain_salt: DOMAIN_SALT,
                executors,
                guardian: env.guardian.pubkey(),
                operator: env.operator.pubkey(),
                rebalance_destination: env.rebalance_destination,
                rent_receiver: env.executor.pubkey(),
            },
        }
        .data(),
        rfq_vault::accounts::Initialize {
            owner: *owner,
            config: config(),
            guard: guard(),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(env),
            usdc_mint: env.usdc,
            program: rfq_vault::ID,
            program_data: program_data(),
            token_program: TOKEN_PROGRAM_ID,
            associated_token_program: associated_token::ID,
            system_program: system_program::ID,
        }
        .to_account_metas(None),
    )
}

fn setup() -> Env {
    let mut svm = LiteSVM::new();
    let bytes = include_bytes!(concat!(
        env!("CARGO_TARGET_TMPDIR"),
        "/../deploy/rfq_vault.so"
    ));
    svm.add_program(rfq_vault::ID, bytes).unwrap();
    set_clock(&mut svm, NOW);

    let env = Env {
        owner: Keypair::new(),
        executor: Keypair::new(),
        guardian: Keypair::new(),
        operator: Keypair::new(),
        solver: SigningKey::from_slice(&[7u8; 32]).unwrap(),
        usdc: Pubkey::new_unique(),
        output_mint: Pubkey::new_unique(),
        rebalance_destination: Pubkey::new_unique(),
        svm,
    };
    let mut env = env;
    for key in [
        env.owner.pubkey(),
        env.executor.pubkey(),
        env.guardian.pubkey(),
        env.operator.pubkey(),
    ] {
        env.svm.airdrop(&key, 100_000_000_000).unwrap();
    }
    let (usdc, output_mint, destination) = (env.usdc, env.output_mint, env.rebalance_destination);
    set_mint(&mut env.svm, &usdc, &Pubkey::new_unique());
    set_mint(&mut env.svm, &output_mint, &Pubkey::new_unique());
    set_token_account(&mut env.svm, &destination, &usdc, &Pubkey::new_unique(), 0);
    set_upgrade_authority(&mut env.svm, &env.owner.pubkey());

    let init = initialize_ix(&env, &env.owner.pubkey());
    let owner = env.owner.insecure_clone();
    send(&mut env.svm, &[init], &owner, &[]).unwrap();

    let vault = vault_usdc(&env);
    set_token_account(
        &mut env.svm,
        &vault,
        &usdc,
        &vault_authority(),
        1_000_000_000,
    );
    env
}

fn user(env: &mut Env, usdc_amount: u64) -> (Keypair, Pubkey) {
    let user = Keypair::new();
    env.svm.airdrop(&user.pubkey(), 10_000_000_000).unwrap();
    let account = ata(&user.pubkey(), &env.usdc);
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &account, &usdc, &user.pubkey(), usdc_amount);
    (user, account)
}

fn deposit_ix(
    env: &Env,
    depositor: &Pubkey,
    quote_id: [u8; 32],
    amount: u64,
    fee: Option<(Pubkey, u64)>,
) -> Instruction {
    ix(
        rfq_vault::instruction::Deposit {
            quote_id,
            amount,
            fee_amount: fee.map_or(0, |f| f.1),
        }
        .data(),
        rfq_vault::accounts::Deposit {
            depositor: *depositor,
            config: config(),
            guard: guard(),
            depositor_usdc: ata(depositor, &env.usdc),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(env),
            fee_receiver_usdc: fee.map(|f| f.0),
            usdc_mint: env.usdc,
            token_program: TOKEN_PROGRAM_ID,
            event_authority: event_authority(),
            program: rfq_vault::ID,
        }
        .to_account_metas(None),
    )
}

fn payout_accounts(
    env: &Env,
    payer: &Pubkey,
    quote_id: &[u8; 32],
    receiver: &Pubkey,
) -> Vec<AccountMeta> {
    rfq_vault::accounts::PayOut {
        payer: *payer,
        config: config(),
        guard: guard(),
        marker: marker(quote_id),
        vault_authority: vault_authority(),
        vault_usdc: vault_usdc(env),
        receiver: *receiver,
        receiver_usdc: ata(receiver, &env.usdc),
        usdc_mint: env.usdc,
        token_program: TOKEN_PROGRAM_ID,
        associated_token_program: associated_token::ID,
        system_program: system_program::ID,
        event_authority: event_authority(),
        program: rfq_vault::ID,
    }
    .to_account_metas(None)
}

fn fulfil_ix(
    env: &Env,
    payer: &Pubkey,
    quote_id: [u8; 32],
    amount: u64,
    receiver: &Pubkey,
    signature: [u8; 65],
) -> Instruction {
    ix(
        rfq_vault::instruction::Fulfil {
            quote_id,
            amount,
            signature,
        }
        .data(),
        payout_accounts(env, payer, &quote_id, receiver),
    )
}

fn signed_fulfil(
    env: &Env,
    payer: &Pubkey,
    quote_id: [u8; 32],
    amount: u64,
    receiver: &Pubkey,
) -> Instruction {
    let signature = sign(
        &env.solver,
        ACTION_FULFIL,
        &quote_id,
        &[&amount.to_le_bytes(), receiver.as_ref()],
    );
    fulfil_ix(env, payer, quote_id, amount, receiver, signature)
}

fn signed_refund(
    env: &Env,
    payer: &Pubkey,
    quote_id: [u8; 32],
    amount: u64,
    receiver: &Pubkey,
) -> Instruction {
    let signature = sign(
        &env.solver,
        ACTION_REFUND,
        &quote_id,
        &[&amount.to_le_bytes(), receiver.as_ref()],
    );
    ix(
        rfq_vault::instruction::Refund {
            quote_id,
            amount,
            signature,
        }
        .data(),
        payout_accounts(env, payer, &quote_id, receiver),
    )
}

fn signed_mark(env: &Env, payer: &Pubkey, quote_id: [u8; 32]) -> Instruction {
    let signature = sign(&env.solver, ACTION_MARK_FOR_REFUND, &quote_id, &[]);
    ix(
        rfq_vault::instruction::MarkForRefund {
            quote_id,
            signature,
        }
        .data(),
        rfq_vault::accounts::MarkForRefund {
            payer: *payer,
            config: config(),
            guard: guard(),
            marker: marker(&quote_id),
            system_program: system_program::ID,
            event_authority: event_authority(),
            program: rfq_vault::ID,
        }
        .to_account_metas(None),
    )
}

fn begin_swap_deposit_ix(
    env: &Env,
    depositor: &Pubkey,
    quote_id: [u8; 32],
    min_amount: u64,
) -> Instruction {
    ix(
        rfq_vault::instruction::BeginSwapDeposit {
            quote_id,
            min_amount,
        }
        .data(),
        rfq_vault::accounts::BeginSwapDeposit {
            depositor: *depositor,
            config: config(),
            guard: guard(),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(env),
            token_program: TOKEN_PROGRAM_ID,
            instructions: solana_instructions_sysvar::ID,
        }
        .to_account_metas(None),
    )
}

fn end_swap_deposit_ix(env: &Env, quote_id: [u8; 32]) -> Instruction {
    ix(
        rfq_vault::instruction::EndSwapDeposit { quote_id }.data(),
        rfq_vault::accounts::EndSwapDeposit {
            guard: guard(),
            vault_usdc: vault_usdc(env),
            event_authority: event_authority(),
            program: rfq_vault::ID,
        }
        .to_account_metas(None),
    )
}

/// Stands in for the 0x swap: a plain token transfer between two accounts.
fn token_transfer_ix(from: &Pubkey, to: &Pubkey, authority: &Pubkey, amount: u64) -> Instruction {
    spl_token::instruction::transfer(&TOKEN_PROGRAM_ID, from, to, authority, &[], amount).unwrap()
}

struct SwapFulfil {
    quote_id: [u8; 32],
    usdc_amount: u64,
    output_mint: Pubkey,
    min_output: u64,
    receiver: Pubkey,
}

fn begin_swap_fulfil_ix(
    env: &Env,
    executor: &Pubkey,
    s: &SwapFulfil,
    signature: [u8; 65],
) -> Instruction {
    let native = s.output_mint == NATIVE_SOL;
    ix(
        rfq_vault::instruction::BeginSwapFulfil {
            quote_id: s.quote_id,
            usdc_amount: s.usdc_amount,
            output_mint: s.output_mint,
            min_output: s.min_output,
            signature,
        }
        .data(),
        rfq_vault::accounts::BeginSwapFulfil {
            executor: *executor,
            config: config(),
            guard: guard(),
            marker: marker(&s.quote_id),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(env),
            executor_usdc: ata(executor, &env.usdc),
            receiver: s.receiver,
            receiver_output: if native {
                s.receiver
            } else {
                ata(&s.receiver, &s.output_mint)
            },
            output_mint: if native {
                system_program::ID
            } else {
                s.output_mint
            },
            output_token_program: if native {
                system_program::ID
            } else {
                TOKEN_PROGRAM_ID
            },
            usdc_mint: env.usdc,
            token_program: TOKEN_PROGRAM_ID,
            associated_token_program: associated_token::ID,
            system_program: system_program::ID,
            instructions: solana_instructions_sysvar::ID,
        }
        .to_account_metas(None),
    )
}

fn sign_swap_fulfil(env: &Env, s: &SwapFulfil) -> [u8; 65] {
    sign(
        &env.solver,
        ACTION_SWAP_FULFIL,
        &s.quote_id,
        &[
            &s.usdc_amount.to_le_bytes(),
            s.output_mint.as_ref(),
            &s.min_output.to_le_bytes(),
            s.receiver.as_ref(),
        ],
    )
}

fn end_swap_fulfil_ix(receiver_output: &Pubkey, quote_id: [u8; 32]) -> Instruction {
    ix(
        rfq_vault::instruction::EndSwapFulfil { quote_id }.data(),
        rfq_vault::accounts::EndSwapFulfil {
            guard: guard(),
            receiver_output: *receiver_output,
            event_authority: event_authority(),
            program: rfq_vault::ID,
        }
        .to_account_metas(None),
    )
}

fn close_markers_ix(rent_receiver: &Pubkey, markers: &[Pubkey]) -> Instruction {
    let mut accounts = rfq_vault::accounts::CloseMarkers {
        config: config(),
        rent_receiver: *rent_receiver,
    }
    .to_account_metas(None);
    accounts.extend(markers.iter().map(|m| AccountMeta::new(*m, false)));
    ix(rfq_vault::instruction::CloseMarkers {}.data(), accounts)
}

fn marker_state(svm: &LiteSVM, quote_id: &[u8; 32]) -> Option<u8> {
    let account = svm.get_account(&marker(quote_id))?;
    if account.data.is_empty() {
        return None;
    }
    Some(
        QuoteMarker::try_deserialize(&mut &account.data[..])
            .unwrap()
            .state,
    )
}

fn owner_ix(data: Vec<u8>, owner: &Pubkey) -> Instruction {
    ix(
        data,
        rfq_vault::accounts::OwnerOnly {
            owner: *owner,
            config: config(),
        }
        .to_account_metas(None),
    )
}

fn pause_ix(authority: &Pubkey, deposits_only: bool) -> Instruction {
    ix(
        rfq_vault::instruction::Pause { deposits_only }.data(),
        rfq_vault::accounts::Pause {
            authority: *authority,
            config: config(),
        }
        .to_account_metas(None),
    )
}

// ---------------------------------------------------------------- initialize

#[test]
fn only_upgrade_authority_can_initialize() {
    let mut svm = LiteSVM::new();
    let bytes = include_bytes!(concat!(
        env!("CARGO_TARGET_TMPDIR"),
        "/../deploy/rfq_vault.so"
    ));
    svm.add_program(rfq_vault::ID, bytes).unwrap();
    let env = Env {
        owner: Keypair::new(),
        executor: Keypair::new(),
        guardian: Keypair::new(),
        operator: Keypair::new(),
        solver: SigningKey::from_slice(&[7u8; 32]).unwrap(),
        usdc: Pubkey::new_unique(),
        output_mint: Pubkey::new_unique(),
        rebalance_destination: Pubkey::new_unique(),
        svm,
    };
    let mut env = env;
    let attacker = Keypair::new();
    env.svm.airdrop(&attacker.pubkey(), 10_000_000_000).unwrap();
    env.svm
        .airdrop(&env.owner.pubkey(), 10_000_000_000)
        .unwrap();
    let usdc = env.usdc;
    set_mint(&mut env.svm, &usdc, &Pubkey::new_unique());
    set_upgrade_authority(&mut env.svm, &env.owner.pubkey());

    let attempt = initialize_ix(&env, &attacker.pubkey());
    assert!(send(&mut env.svm, &[attempt], &attacker, &[]).is_err());

    let real = initialize_ix(&env, &env.owner.pubkey());
    let owner = env.owner.insecure_clone();
    send(&mut env.svm, &[real], &owner, &[]).unwrap();
}

// ---------------------------------------------------------------- deposits

#[test]
fn deposit_moves_amount_and_fee() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 1_000_000);
    let fee_account = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &fee_account, &usdc, &Pubkey::new_unique(), 0);
    let vault_before = token_balance(&env.svm, &vault_usdc(&env));

    let deposit = deposit_ix(
        &env,
        &user.pubkey(),
        fresh_quote(1),
        900_000,
        Some((fee_account, 100_000)),
    );
    send(&mut env.svm, &[deposit], &user, &[]).unwrap();

    assert_eq!(
        token_balance(&env.svm, &vault_usdc(&env)),
        vault_before + 900_000
    );
    assert_eq!(token_balance(&env.svm, &fee_account), 100_000);
    assert_eq!(token_balance(&env.svm, &user_usdc), 0);
}

#[test]
fn deposit_with_fee_needs_fee_account() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let mut deposit = deposit_ix(&env, &user.pubkey(), fresh_quote(1), 900_000, None);
    deposit.data = rfq_vault::instruction::Deposit {
        quote_id: fresh_quote(1),
        amount: 900_000,
        fee_amount: 1,
    }
    .data();
    assert!(send(&mut env.svm, &[deposit], &user, &[]).is_err());
}

#[test]
fn deposit_after_deposit_deadline_fails() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let late = quote_id(NOW - 1, NOW + 7 * DAY, 1);
    let deposit = deposit_ix(&env, &user.pubkey(), late, 1_000, None);
    let err = send(&mut env.svm, &[deposit], &user, &[]).unwrap_err();
    assert!(err.contains("DepositDeadlinePassed"), "{err}");
}

#[test]
fn deposit_with_unknown_quote_version_fails() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let mut id = fresh_quote(1);
    id[0] = 2;
    let deposit = deposit_ix(&env, &user.pubkey(), id, 1_000, None);
    assert!(send(&mut env.svm, &[deposit], &user, &[]).is_err());
}

#[test]
fn deposits_only_pause_blocks_deposits_but_not_settlement() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let guardian = env.guardian.insecure_clone();
    send(
        &mut env.svm,
        &[pause_ix(&guardian.pubkey(), true)],
        &guardian,
        &[],
    )
    .unwrap();

    let deposit = deposit_ix(&env, &user.pubkey(), fresh_quote(1), 1_000, None);
    assert!(send(&mut env.svm, &[deposit], &user, &[])
        .unwrap_err()
        .contains("DepositsPaused"));

    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let fulfil = signed_fulfil(&env, &executor.pubkey(), fresh_quote(2), 5_000, &receiver);
    send(&mut env.svm, &[fulfil], &executor, &[]).unwrap();
}

#[test]
fn full_pause_blocks_settlement_and_only_owner_unpauses() {
    let mut env = setup();
    let guardian = env.guardian.insecure_clone();
    send(
        &mut env.svm,
        &[pause_ix(&guardian.pubkey(), false)],
        &guardian,
        &[],
    )
    .unwrap();

    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let fulfil = signed_fulfil(&env, &executor.pubkey(), fresh_quote(2), 5_000, &receiver);
    assert!(send(&mut env.svm, &[fulfil.clone()], &executor, &[])
        .unwrap_err()
        .contains("Paused"));

    let unpause = rfq_vault::instruction::Unpause {}.data();
    assert!(send(
        &mut env.svm,
        &[owner_ix(unpause.clone(), &guardian.pubkey())],
        &guardian,
        &[]
    )
    .is_err());
    let owner = env.owner.insecure_clone();
    send(
        &mut env.svm,
        &[owner_ix(unpause, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();
    send(&mut env.svm, &[fulfil], &executor, &[]).unwrap();
}

// ---------------------------------------------------------------- fulfil / mark / refund

#[test]
fn fulfil_pays_receiver_once() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let id = fresh_quote(3);

    let fulfil = signed_fulfil(&env, &executor.pubkey(), id, 250_000, &receiver);
    send(&mut env.svm, &[fulfil.clone()], &executor, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 250_000);
    assert_eq!(marker_state(&env.svm, &id), Some(MARKER_FULFILLED));

    assert!(send(&mut env.svm, &[fulfil], &executor, &[]).is_err());
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 250_000);
}

#[test]
fn anyone_can_submit_a_valid_signature_but_funds_go_to_signed_receiver() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let (stranger, _) = user(&mut env, 0);
    let id = fresh_quote(3);
    let fulfil = signed_fulfil(&env, &stranger.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[fulfil], &stranger, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 1_000);
}

#[test]
fn fulfil_rejects_wrong_signer_amount_or_receiver() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let id = fresh_quote(4);

    let other = SigningKey::from_slice(&[9u8; 32]).unwrap();
    let bad = sign(
        &other,
        ACTION_FULFIL,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let ix1 = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, bad);
    assert!(send(&mut env.svm, &[ix1], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));

    let good = sign(
        &env.solver,
        ACTION_FULFIL,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let ix2 = fulfil_ix(&env, &executor.pubkey(), id, 2_000, &receiver, good);
    assert!(send(&mut env.svm, &[ix2], &executor, &[]).is_err());

    let attacker = Pubkey::new_unique();
    let ix3 = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &attacker, good);
    assert!(send(&mut env.svm, &[ix3], &executor, &[]).is_err());

    let refund_sig_as_fulfil = sign(
        &env.solver,
        ACTION_REFUND,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let ix4 = fulfil_ix(
        &env,
        &executor.pubkey(),
        id,
        1_000,
        &receiver,
        refund_sig_as_fulfil,
    );
    assert!(send(&mut env.svm, &[ix4], &executor, &[]).is_err());
}

#[test]
fn fulfil_and_mark_are_mutually_exclusive() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();

    let a = fresh_quote(5);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), a, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    let ix_ = signed_mark(&env, &executor.pubkey(), a);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
    assert_eq!(marker_state(&env.svm, &a), Some(MARKER_FULFILLED));

    let b = fresh_quote(6);
    let ix_ = signed_mark(&env, &executor.pubkey(), b);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    let ix_ = signed_fulfil(&env, &executor.pubkey(), b, 1_000, &receiver);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
    assert_eq!(marker_state(&env.svm, &b), Some(MARKER_MARKED_FOR_REFUND));
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 1_000);
}

#[test]
fn refund_pays_once() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let id = fresh_quote(7);
    let refund = signed_refund(&env, &executor.pubkey(), id, 3_000, &receiver);
    send(&mut env.svm, &[refund.clone()], &executor, &[]).unwrap();
    assert!(send(&mut env.svm, &[refund], &executor, &[]).is_err());
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 3_000);
    assert_eq!(marker_state(&env.svm, &id), Some(MARKER_REFUNDED));
}

#[test]
fn signed_actions_fail_after_settle_deadline() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let id = fresh_quote(8);
    set_clock(&mut env.svm, NOW + 7 * DAY + 1);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    let err = send(&mut env.svm, &[ix_], &executor, &[]).unwrap_err();
    assert!(err.contains("SettleDeadlinePassed"), "{err}");
    let ix_ = signed_mark(&env, &executor.pubkey(), id);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
    let ix_ = signed_refund(&env, &executor.pubkey(), id, 1_000, &receiver);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
}

#[test]
fn far_future_settle_deadline_is_rejected() {
    let mut env = setup();
    let receiver = Pubkey::new_unique();
    let executor = env.executor.insecure_clone();
    let id = quote_id(NOW + 900, NOW + 31 * DAY, 9);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    let err = send(&mut env.svm, &[ix_], &executor, &[]).unwrap_err();
    assert!(err.contains("SettleDeadlineTooFar"), "{err}");
}

// ---------------------------------------------------------------- swap deposit

#[test]
fn swap_deposit_records_measured_output() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let id = fresh_quote(10);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 400_000),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 450_000),
        end_swap_deposit_ix(&env, id),
    ];
    let before = token_balance(&env.svm, &vault);
    send(&mut env.svm, &ixs, &user, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &vault), before + 450_000);
}

#[test]
fn swap_deposit_below_minimum_fails() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let id = fresh_quote(11);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 400_000),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 399_999),
        end_swap_deposit_ix(&env, id),
    ];
    assert!(send(&mut env.svm, &ixs, &user, &[])
        .unwrap_err()
        .contains("InsufficientOutput"));
}

#[test]
fn swap_deposit_without_end_fails() {
    let mut env = setup();
    let (user, _) = user(&mut env, 500_000);
    let id = fresh_quote(12);
    let ixs = [begin_swap_deposit_ix(&env, &user.pubkey(), id, 1)];
    assert!(send(&mut env.svm, &ixs, &user, &[])
        .unwrap_err()
        .contains("MissingEndInstruction"));

    let other = fresh_quote(13);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        end_swap_deposit_ix(&env, other),
    ];
    assert!(send(&mut env.svm, &ixs, &user, &[]).is_err());
}

#[test]
fn nested_deposit_inside_swap_deposit_is_blocked() {
    let mut env = setup();
    let (user, _) = user(&mut env, 500_000);
    let (q1, q2) = (fresh_quote(14), fresh_quote(15));
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), q1, 100_000),
        deposit_ix(&env, &user.pubkey(), q2, 100_000, None),
        end_swap_deposit_ix(&env, q1),
    ];
    assert!(send(&mut env.svm, &ixs, &user, &[])
        .unwrap_err()
        .contains("SwapInProgress"));
}

#[test]
fn payout_inside_swap_deposit_is_blocked() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(16);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 100),
        signed_fulfil(&env, &user.pubkey(), fresh_quote(17), 1_000, &receiver),
        end_swap_deposit_ix(&env, id),
    ];
    assert!(send(&mut env.svm, &ixs, &user, &[])
        .unwrap_err()
        .contains("SwapInProgress"));
}

// ---------------------------------------------------------------- swap fulfil

fn fund_executor_output(env: &mut Env, amount: u64) -> Pubkey {
    let account = ata(&env.executor.pubkey(), &env.output_mint);
    let (mint, executor) = (env.output_mint, env.executor.pubkey());
    set_token_account(&mut env.svm, &account, &mint, &executor, amount);
    account
}

#[test]
fn swap_fulfil_checks_receiver_output() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let executor_output = fund_executor_output(&mut env, 10_000_000);
    let receiver_output = ata(&receiver, &env.output_mint);
    let (mint, r) = (env.output_mint, receiver);
    set_token_account(&mut env.svm, &receiver_output, &mint, &r, 0);

    let s = SwapFulfil {
        quote_id: fresh_quote(20),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 900_000,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let vault_before = token_balance(&env.svm, &vault_usdc(&env));

    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        token_transfer_ix(
            &executor_output,
            &receiver_output,
            &executor.pubkey(),
            950_000,
        ),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    send(&mut env.svm, &ixs, &executor, &[]).unwrap();

    assert_eq!(token_balance(&env.svm, &receiver_output), 950_000);
    assert_eq!(
        token_balance(&env.svm, &vault_usdc(&env)),
        vault_before - 100_000
    );
    assert_eq!(
        token_balance(&env.svm, &ata(&executor.pubkey(), &env.usdc)),
        100_000
    );
    assert_eq!(marker_state(&env.svm, &s.quote_id), Some(MARKER_FULFILLED));

    let replay = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        token_transfer_ix(
            &executor_output,
            &receiver_output,
            &executor.pubkey(),
            950_000,
        ),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    assert!(send(&mut env.svm, &replay, &executor, &[]).is_err());
}

#[test]
fn swap_fulfil_below_min_output_reverts_everything() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let executor_output = fund_executor_output(&mut env, 10_000_000);
    let receiver_output = ata(&receiver, &env.output_mint);
    let (mint, r) = (env.output_mint, receiver);
    set_token_account(&mut env.svm, &receiver_output, &mint, &r, 0);

    let s = SwapFulfil {
        quote_id: fresh_quote(21),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 900_000,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let vault_before = token_balance(&env.svm, &vault_usdc(&env));
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        token_transfer_ix(
            &executor_output,
            &receiver_output,
            &executor.pubkey(),
            899_999,
        ),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InsufficientOutput"));
    assert_eq!(token_balance(&env.svm, &vault_usdc(&env)), vault_before);
    assert_eq!(marker_state(&env.svm, &s.quote_id), None);
}

#[test]
fn swap_fulfil_requires_configured_executor() {
    let mut env = setup();
    let (stranger, _) = user(&mut env, 0);
    let receiver = Pubkey::new_unique();
    let s = SwapFulfil {
        quote_id: fresh_quote(22),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let receiver_output = ata(&receiver, &env.output_mint);
    let ixs = [
        begin_swap_fulfil_ix(&env, &stranger.pubkey(), &s, signature),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &stranger, &[])
        .unwrap_err()
        .contains("Unauthorized"));
}

#[test]
fn swap_fulfil_rejects_unsigned_receiver_output() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let s = SwapFulfil {
        quote_id: fresh_quote(23),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let mut begin = begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature);
    let attacker_output = Pubkey::new_unique();
    begin.accounts[8] = AccountMeta::new_readonly(attacker_output, false);
    let ixs = [begin, end_swap_fulfil_ix(&attacker_output, s.quote_id)];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InvalidAccount"));
}

#[test]
fn swap_fulfil_native_sol_output() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    env.svm.airdrop(&receiver, 1_000_000).unwrap();
    let s = SwapFulfil {
        quote_id: fresh_quote(24),
        usdc_amount: 100_000,
        output_mint: NATIVE_SOL,
        min_output: 5_000_000,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        system_instruction::transfer(&executor.pubkey(), &receiver, 5_000_000),
        end_swap_fulfil_ix(&receiver, s.quote_id),
    ];
    send(&mut env.svm, &ixs, &executor, &[]).unwrap();
    assert_eq!(env.svm.get_balance(&receiver).unwrap(), 6_000_000);
}

// ---------------------------------------------------------------- closing markers

#[test]
fn markers_close_only_after_deadline_and_never_reopen() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let (fulfilled, marked) = (fresh_quote(30), fresh_quote(31));
    let fulfil = signed_fulfil(&env, &executor.pubkey(), fulfilled, 1_000, &receiver);
    send(&mut env.svm, &[fulfil.clone()], &executor, &[]).unwrap();
    let ix_ = signed_mark(&env, &executor.pubkey(), marked);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();

    let close = close_markers_ix(&executor.pubkey(), &[marker(&fulfilled)]);
    set_clock(&mut env.svm, NOW + 7 * DAY + DAY);
    assert!(send(&mut env.svm, &[close.clone()], &executor, &[])
        .unwrap_err()
        .contains("MarkerNotClosable"));

    set_clock(&mut env.svm, NOW + 7 * DAY + DAY + 1);
    let marked_close = close_markers_ix(&executor.pubkey(), &[marker(&marked)]);
    assert!(send(&mut env.svm, &[marked_close], &executor, &[])
        .unwrap_err()
        .contains("MarkerNotClosable"));

    let rent = env.svm.get_balance(&marker(&fulfilled)).unwrap();
    let before = env.svm.get_balance(&executor.pubkey()).unwrap();
    send(&mut env.svm, &[close], &executor, &[]).unwrap();
    assert_eq!(marker_state(&env.svm, &fulfilled), None);
    assert_eq!(
        env.svm.get_balance(&executor.pubkey()).unwrap(),
        before + rent - 5_000
    );

    let err = send(&mut env.svm, &[fulfil], &executor, &[]).unwrap_err();
    assert!(err.contains("SettleDeadlinePassed"), "{err}");
}

#[test]
fn close_markers_rejects_other_accounts_and_wrong_receiver() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    set_clock(&mut env.svm, NOW + 60 * DAY);
    let close_config = close_markers_ix(&executor.pubkey(), &[config()]);
    assert!(send(&mut env.svm, &[close_config], &executor, &[]).is_err());

    let receiver = Pubkey::new_unique();
    set_clock(&mut env.svm, NOW);
    let id = fresh_quote(32);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    set_clock(&mut env.svm, NOW + 9 * DAY);
    let (thief, _) = user(&mut env, 0);
    let steal = close_markers_ix(&thief.pubkey(), &[marker(&id)]);
    assert!(send(&mut env.svm, &[steal], &thief, &[]).is_err());
}

// ---------------------------------------------------------------- admin

#[test]
fn rebalance_withdraw_goes_only_to_configured_destination() {
    let mut env = setup();
    let operator = env.operator.insecure_clone();
    let accounts = |destination: Pubkey| {
        rfq_vault::accounts::WithdrawForRebalance {
            operator: operator.pubkey(),
            config: config(),
            guard: guard(),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(&env),
            destination,
            usdc_mint: env.usdc,
            token_program: TOKEN_PROGRAM_ID,
        }
        .to_account_metas(None)
    };
    let data = rfq_vault::instruction::WithdrawForRebalance { amount: 10_000 }.data();
    let other = Pubkey::new_unique();
    let wrong = ix(data.clone(), accounts(other));
    let right = ix(data, accounts(env.rebalance_destination));
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &other, &usdc, &operator.pubkey(), 0);
    assert!(send(&mut env.svm, &[wrong], &operator, &[]).is_err());
    send(&mut env.svm, &[right], &operator, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &env.rebalance_destination), 10_000);
}

#[test]
fn only_owner_changes_config_and_owner_transfer_is_two_step() {
    let mut env = setup();
    let guardian = env.guardian.insecure_clone();
    let owner = env.owner.insecure_clone();
    let update = rfq_vault::instruction::SetConfig {
        update: ConfigUpdate {
            solver: Some([1u8; 20]),
            ..Default::default()
        },
    }
    .data();
    assert!(send(
        &mut env.svm,
        &[owner_ix(update.clone(), &guardian.pubkey())],
        &guardian,
        &[]
    )
    .is_err());
    send(
        &mut env.svm,
        &[owner_ix(update, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();

    let new_owner = Keypair::new();
    env.svm.airdrop(&new_owner.pubkey(), 1_000_000_000).unwrap();
    let propose = rfq_vault::instruction::ProposeOwner {
        new_owner: new_owner.pubkey(),
    }
    .data();
    send(
        &mut env.svm,
        &[owner_ix(propose, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();
    let accept = ix(
        rfq_vault::instruction::AcceptOwner {}.data(),
        rfq_vault::accounts::AcceptOwner {
            pending_owner: new_owner.pubkey(),
            config: config(),
        }
        .to_account_metas(None),
    );
    send(&mut env.svm, &[accept], &new_owner, &[]).unwrap();
    let unpause = rfq_vault::instruction::Unpause {}.data();
    assert!(send(
        &mut env.svm,
        &[owner_ix(unpause.clone(), &owner.pubkey())],
        &owner,
        &[]
    )
    .is_err());
    send(
        &mut env.svm,
        &[owner_ix(unpause, &new_owner.pubkey())],
        &new_owner,
        &[],
    )
    .unwrap();
}

// ================================================================ security
//
// Each test below plays an attacker (or a buggy operator) against one rule the
// vault depends on, and checks that the rule holds and that no funds move.

const SECP256K1_N: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xba, 0xae, 0xdc, 0xe6, 0xaf, 0x48, 0xa0, 0x3b, 0xbf, 0xd2, 0x5e, 0x8c, 0xd0, 0x36, 0x41, 0x41,
];

/// The other valid signature for the same message: (r, n - s) with the recovery bit flipped.
fn malleate(signature: [u8; 65]) -> [u8; 65] {
    let mut out = signature;
    let mut borrow = 0i16;
    for i in (0..32).rev() {
        let mut diff = SECP256K1_N[i] as i16 - signature[32 + i] as i16 - borrow;
        borrow = if diff < 0 { 1 } else { 0 };
        if diff < 0 {
            diff += 256;
        }
        out[32 + i] = diff as u8;
    }
    out[64] = if signature[64] == 27 { 28 } else { 27 };
    out
}

fn fulfil_signature(env: &Env, quote_id: &[u8; 32], amount: u64, receiver: &Pubkey) -> [u8; 65] {
    sign(
        &env.solver,
        ACTION_FULFIL,
        quote_id,
        &[&amount.to_le_bytes(), receiver.as_ref()],
    )
}

fn rescue_ix(
    _env: &Env,
    signer: &Pubkey,
    from: Pubkey,
    to: Pubkey,
    mint: Pubkey,
    amount: u64,
) -> Instruction {
    ix(
        rfq_vault::instruction::Rescue { amount }.data(),
        rfq_vault::accounts::Rescue {
            owner: *signer,
            config: config(),
            guard: guard(),
            vault_authority: vault_authority(),
            from,
            to,
            mint,
            token_program: TOKEN_PROGRAM_ID,
        }
        .to_account_metas(None),
    )
}

// ---------------------------------------------------------------- signature domain

#[test]
fn signature_for_one_quote_cannot_pay_another() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let (signed_for, used_for) = (fresh_quote(40), fresh_quote(41));
    let signature = fulfil_signature(&env, &signed_for, 1_000, &receiver);
    let attempt = fulfil_ix(
        &env,
        &executor.pubkey(),
        used_for,
        1_000,
        &receiver,
        signature,
    );
    let err = send(&mut env.svm, &[attempt], &executor, &[]).unwrap_err();
    assert!(err.contains("InvalidSignature"), "{err}");
}

#[test]
fn signature_bound_to_another_vault_config_is_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(42);
    let other_config = Pubkey::new_unique();
    let hash = message_hash(
        &other_config,
        &DOMAIN_SALT,
        ACTION_FULFIL,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let digest =
        solana_keccak_hasher::hashv(&[b"\x19Ethereum Signed Message:\n32", &hash]).to_bytes();
    let (signature, recovery_id) = env.solver.sign_prehash_recoverable(&digest).unwrap();
    let mut bytes = [0u8; 65];
    bytes[..64].copy_from_slice(&signature.to_bytes());
    bytes[64] = 27 + recovery_id.to_byte();
    let attempt = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, bytes);
    assert!(send(&mut env.svm, &[attempt], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));
}

#[test]
fn signature_without_eip191_prefix_is_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(43);
    let hash = message_hash(
        &config(),
        &DOMAIN_SALT,
        ACTION_FULFIL,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let (signature, recovery_id) = env.solver.sign_prehash_recoverable(&hash).unwrap();
    let mut bytes = [0u8; 65];
    bytes[..64].copy_from_slice(&signature.to_bytes());
    bytes[64] = 27 + recovery_id.to_byte();
    let attempt = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, bytes);
    assert!(send(&mut env.svm, &[attempt], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));
}

#[test]
fn recovery_byte_accepts_0_1_27_28_only() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();

    let id = fresh_quote(44);
    let mut zero_based = fulfil_signature(&env, &id, 1_000, &receiver);
    zero_based[64] -= 27;
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, zero_based);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();

    let id = fresh_quote(45);
    let mut bad = fulfil_signature(&env, &id, 1_000, &receiver);
    bad[64] = 29;
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, bad);
    assert!(send(&mut env.svm, &[ix_], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));
}

#[test]
fn malleated_signature_cannot_pay_twice() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(46);
    let signature = fulfil_signature(&env, &id, 1_000, &receiver);
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, signature);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();

    let twin = fulfil_ix(
        &env,
        &executor.pubkey(),
        id,
        1_000,
        &receiver,
        malleate(signature),
    );
    assert!(send(&mut env.svm, &[twin], &executor, &[]).is_err());
    assert_eq!(token_balance(&env.svm, &ata(&receiver, &env.usdc)), 1_000);
}

#[test]
fn signatures_for_one_action_cannot_be_used_for_another() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(47);

    // A mark-for-refund signature reused as a fulfil (no amount or receiver signed).
    let mark_sig = sign(&env.solver, ACTION_MARK_FOR_REFUND, &id, &[]);
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, mark_sig);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());

    // A swap-fulfil signature reused as a direct fulfil of the same amount.
    let swap_sig = sign(
        &env.solver,
        ACTION_SWAP_FULFIL,
        &id,
        &[
            &1_000u64.to_le_bytes(),
            env.output_mint.as_ref(),
            &1u64.to_le_bytes(),
            receiver.as_ref(),
        ],
    );
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, swap_sig);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());

    // A fulfil signature reused as a refund.
    let fulfil_sig = fulfil_signature(&env, &id, 1_000, &receiver);
    let refund = ix(
        rfq_vault::instruction::Refund {
            quote_id: id,
            amount: 1_000,
            signature: fulfil_sig,
        }
        .data(),
        payout_accounts(&env, &executor.pubkey(), &id, &receiver),
    );
    assert!(send(&mut env.svm, &[refund], &executor, &[]).is_err());
    assert_eq!(marker_state(&env.svm, &id), None);
}

#[test]
fn rotated_solver_key_invalidates_old_signatures() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let owner = env.owner.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(48);
    let old = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);

    let new_solver = SigningKey::from_slice(&[11u8; 32]).unwrap();
    let update = rfq_vault::instruction::SetConfig {
        update: ConfigUpdate {
            solver: Some(eth_address(&new_solver)),
            ..Default::default()
        },
    }
    .data();
    send(
        &mut env.svm,
        &[owner_ix(update, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();

    assert!(send(&mut env.svm, &[old], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));
    env.solver = new_solver;
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
}

// ---------------------------------------------------------------- account substitution

#[test]
fn fulfil_cannot_pay_into_a_non_associated_receiver_account() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(50);
    let other = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &other, &usdc, &receiver, 0);
    let mut fulfil = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    fulfil.accounts[7] = AccountMeta::new(other, false);
    assert!(send(&mut env.svm, &[fulfil], &executor, &[]).is_err());
    assert_eq!(token_balance(&env.svm, &other), 0);
}

#[test]
fn fulfil_rejects_a_substituted_vault_config_guard_or_mint() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(51);
    let fake = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &fake, &usdc, &executor.pubkey(), 5_000_000);
    let fake_mint = Pubkey::new_unique();
    set_mint(&mut env.svm, &fake_mint, &Pubkey::new_unique());

    for (index, replacement) in [(1, fake), (2, fake), (4, fake), (5, fake), (8, fake_mint)] {
        let mut fulfil = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
        fulfil.accounts[index].pubkey = replacement;
        assert!(
            send(&mut env.svm, &[fulfil], &executor, &[]).is_err(),
            "account {index} substitution was accepted"
        );
    }
    assert_eq!(marker_state(&env.svm, &id), None);
}

#[test]
fn deposit_cannot_spend_someone_elses_usdc() {
    let mut env = setup();
    let (victim, victim_usdc) = user(&mut env, 1_000_000);
    let (attacker, _) = user(&mut env, 0);
    let mut deposit = deposit_ix(&env, &attacker.pubkey(), fresh_quote(52), 1_000_000, None);
    deposit.accounts[3].pubkey = victim_usdc;
    assert!(send(&mut env.svm, &[deposit], &attacker, &[]).is_err());
    assert_eq!(token_balance(&env.svm, &victim_usdc), 1_000_000);
    let _ = victim;
}

#[test]
fn deposit_cannot_be_redirected_or_use_another_mint() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let attacker_vault = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &attacker_vault, &usdc, &vault_authority(), 0);

    let mut redirected = deposit_ix(&env, &user.pubkey(), fresh_quote(53), 1_000, None);
    redirected.accounts[5].pubkey = attacker_vault;
    assert!(send(&mut env.svm, &[redirected], &user, &[]).is_err());

    let fake_mint = Pubkey::new_unique();
    set_mint(&mut env.svm, &fake_mint, &Pubkey::new_unique());
    let mut wrong_mint = deposit_ix(&env, &user.pubkey(), fresh_quote(54), 1_000, None);
    wrong_mint.accounts[7].pubkey = fake_mint;
    assert!(send(&mut env.svm, &[wrong_mint], &user, &[]).is_err());
}

#[test]
fn fee_account_must_hold_usdc() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let fee_account = Pubkey::new_unique();
    let output = env.output_mint;
    set_token_account(
        &mut env.svm,
        &fee_account,
        &output,
        &Pubkey::new_unique(),
        0,
    );
    let deposit = deposit_ix(
        &env,
        &user.pubkey(),
        fresh_quote(55),
        900_000,
        Some((fee_account, 100_000)),
    );
    assert!(send(&mut env.svm, &[deposit], &user, &[]).is_err());
}

#[test]
fn zero_amount_deposits_and_payouts_are_rejected() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let deposit = deposit_ix(&env, &user.pubkey(), fresh_quote(56), 0, None);
    assert!(send(&mut env.svm, &[deposit], &user, &[])
        .unwrap_err()
        .contains("ZeroAmount"));

    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let fulfil = signed_fulfil(&env, &executor.pubkey(), fresh_quote(57), 0, &receiver);
    assert!(send(&mut env.svm, &[fulfil], &executor, &[])
        .unwrap_err()
        .contains("ZeroAmount"));
}

#[test]
fn payout_larger_than_vault_balance_fails_without_a_marker() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(58);
    let balance = token_balance(&env.svm, &vault_usdc(&env));
    let fulfil = signed_fulfil(&env, &executor.pubkey(), id, balance + 1, &receiver);
    assert!(send(&mut env.svm, &[fulfil], &executor, &[]).is_err());
    assert_eq!(marker_state(&env.svm, &id), None);
    assert_eq!(token_balance(&env.svm, &vault_usdc(&env)), balance);
}

// ---------------------------------------------------------------- swap guard abuse

#[test]
fn end_without_begin_fails() {
    let mut env = setup();
    let (user, _) = user(&mut env, 0);
    let id = fresh_quote(60);
    let rejected = |err: String| err.contains("NoSwapInProgress") || err.contains("InvalidAccount");
    let end = end_swap_deposit_ix(&env, id);
    assert!(rejected(
        send(&mut env.svm, &[end], &user, &[]).unwrap_err()
    ));
    let end = end_swap_fulfil_ix(&ata(&user.pubkey(), &env.output_mint), id);
    assert!(rejected(
        send(&mut env.svm, &[end], &user, &[]).unwrap_err()
    ));
}

#[test]
fn two_swap_deposits_cannot_interleave() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let (q1, q2) = (fresh_quote(61), fresh_quote(62));
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), q1, 100_000),
        begin_swap_deposit_ix(&env, &user.pubkey(), q2, 100_000),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 100_000),
        end_swap_deposit_ix(&env, q2),
        end_swap_deposit_ix(&env, q1),
    ];
    assert!(send(&mut env.svm, &ixs, &user, &[])
        .unwrap_err()
        .contains("SwapInProgress"));
}

#[test]
fn swap_deposit_end_cannot_close_a_swap_fulfil() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let s = SwapFulfil {
        quote_id: fresh_quote(63),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let receiver_output = ata(&receiver, &env.output_mint);
    // The begin looks for an end_swap_fulfil, so pair it with the wrong end on purpose.
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        end_swap_deposit_ix(&env, s.quote_id),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[]).is_err());
    assert_eq!(marker_state(&env.svm, &s.quote_id), None);
}

#[test]
fn guard_is_idle_after_every_completed_swap() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let id = fresh_quote(64);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 10),
        end_swap_deposit_ix(&env, id),
    ];
    send(&mut env.svm, &ixs, &user, &[]).unwrap();
    let guard = env.svm.get_account(&guard()).unwrap();
    let state = rfq_vault::state::Guard::try_deserialize(&mut &guard.data[..]).unwrap();
    assert_eq!(state.state, GUARD_IDLE);

    let deposit = deposit_ix(&env, &user.pubkey(), fresh_quote(65), 10, None);
    send(&mut env.svm, &[deposit], &user, &[]).unwrap();
}

#[test]
fn swap_fulfil_output_mint_must_match_the_signed_mint() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let s = SwapFulfil {
        quote_id: fresh_quote(66),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let cheap_mint = Pubkey::new_unique();
    set_mint(&mut env.svm, &cheap_mint, &Pubkey::new_unique());
    let cheap_output = ata(&receiver, &cheap_mint);

    let mut begin = begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature);
    begin.accounts[8].pubkey = cheap_output;
    begin.accounts[9].pubkey = cheap_mint;
    let ixs = [begin, end_swap_fulfil_ix(&cheap_output, s.quote_id)];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InvalidAccount"));

    let mut begin = begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature);
    begin.accounts[10].pubkey = system_program::ID;
    let ixs = [
        begin,
        end_swap_fulfil_ix(&ata(&receiver, &env.output_mint), s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InvalidAccount"));
}

#[test]
fn swap_fulfil_end_must_measure_the_recorded_account() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let executor_output = fund_executor_output(&mut env, 10_000_000);
    let s = SwapFulfil {
        quote_id: fresh_quote(67),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        end_swap_fulfil_ix(&executor_output, s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InvalidAccount"));
}

#[test]
fn swap_fulfil_marker_blocks_a_later_direct_fulfil() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let executor_output = fund_executor_output(&mut env, 10_000_000);
    let receiver_output = ata(&receiver, &env.output_mint);
    let mint = env.output_mint;
    set_token_account(&mut env.svm, &receiver_output, &mint, &receiver, 0);
    let s = SwapFulfil {
        quote_id: fresh_quote(68),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 10,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        token_transfer_ix(&executor_output, &receiver_output, &executor.pubkey(), 10),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    send(&mut env.svm, &ixs, &executor, &[]).unwrap();

    let ix_ = signed_fulfil(&env, &executor.pubkey(), s.quote_id, 100_000, &receiver);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
    let ix_ = signed_mark(&env, &executor.pubkey(), s.quote_id);
    assert!(send(&mut env.svm, &[ix_], &executor, &[]).is_err());
}

#[test]
fn removed_executor_can_no_longer_swap_fulfil() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let owner = env.owner.insecure_clone();
    let update = rfq_vault::instruction::SetConfig {
        update: ConfigUpdate {
            executors: Some([Pubkey::default(); MAX_EXECUTORS]),
            ..Default::default()
        },
    }
    .data();
    send(
        &mut env.svm,
        &[owner_ix(update, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();

    let receiver = Pubkey::new_unique();
    let s = SwapFulfil {
        quote_id: fresh_quote(69),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 1,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        end_swap_fulfil_ix(&ata(&receiver, &env.output_mint), s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("Unauthorized"));
}

// ---------------------------------------------------------------- deadlines at the boundary

#[test]
fn deadlines_are_inclusive_at_the_exact_second() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = quote_id(NOW, NOW + DAY, 70);

    let deposit = deposit_ix(&env, &user.pubkey(), id, 10, None);
    send(&mut env.svm, &[deposit], &user, &[]).unwrap();
    set_clock(&mut env.svm, NOW + 1);
    let deposit = deposit_ix(&env, &user.pubkey(), id, 10, None);
    assert!(send(&mut env.svm, &[deposit], &user, &[]).is_err());

    set_clock(&mut env.svm, NOW + DAY);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 10, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
}

#[test]
fn closing_markers_works_while_paused_and_returns_refunded_rent() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let guardian = env.guardian.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(71);
    let ix_ = signed_refund(&env, &executor.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    send(
        &mut env.svm,
        &[pause_ix(&guardian.pubkey(), false)],
        &guardian,
        &[],
    )
    .unwrap();

    set_clock(&mut env.svm, NOW + 9 * DAY);
    send(
        &mut env.svm,
        &[close_markers_ix(&executor.pubkey(), &[marker(&id)])],
        &executor,
        &[],
    )
    .unwrap();
    assert_eq!(marker_state(&env.svm, &id), None);
}

#[test]
fn the_same_marker_twice_in_one_close_fails() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(72);
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    set_clock(&mut env.svm, NOW + 9 * DAY);
    let rent = env.svm.get_balance(&marker(&id)).unwrap();
    let before = env.svm.get_balance(&executor.pubkey()).unwrap();
    let close = close_markers_ix(&executor.pubkey(), &[marker(&id), marker(&id)]);
    let _ = send(&mut env.svm, &[close], &executor, &[]);
    let after = env.svm.get_balance(&executor.pubkey()).unwrap();
    assert!(after <= before + rent, "rent paid out more than once");
}

// ---------------------------------------------------------------- admin abuse

#[test]
fn initialize_cannot_run_twice() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let again = initialize_ix(&env, &owner.pubkey());
    assert!(send(&mut env.svm, &[again], &owner, &[]).is_err());
}

#[test]
fn only_guardian_or_owner_can_pause() {
    let mut env = setup();
    let (stranger, _) = user(&mut env, 0);
    assert!(send(
        &mut env.svm,
        &[pause_ix(&stranger.pubkey(), false)],
        &stranger,
        &[]
    )
    .is_err());
    let operator = env.operator.insecure_clone();
    assert!(send(
        &mut env.svm,
        &[pause_ix(&operator.pubkey(), true)],
        &operator,
        &[]
    )
    .is_err());
    let owner = env.owner.insecure_clone();
    send(
        &mut env.svm,
        &[pause_ix(&owner.pubkey(), true)],
        &owner,
        &[],
    )
    .unwrap();
}

#[test]
fn rescue_is_owner_only() {
    let mut env = setup();
    let guardian = env.guardian.insecure_clone();
    let owner = env.owner.insecure_clone();
    let to = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &to, &usdc, &owner.pubkey(), 0);
    let vault = vault_usdc(&env);

    let attempt = rescue_ix(&env, &guardian.pubkey(), vault, to, usdc, 1_000);
    assert!(send(&mut env.svm, &[attempt], &guardian, &[]).is_err());
    let rescue = rescue_ix(&env, &owner.pubkey(), vault, to, usdc, 1_000);
    send(&mut env.svm, &[rescue], &owner, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &to), 1_000);
}

#[test]
fn rescue_recovers_other_tokens_sent_to_the_vault() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let stray = ata(&vault_authority(), &env.output_mint);
    let to = Pubkey::new_unique();
    let mint = env.output_mint;
    set_token_account(&mut env.svm, &stray, &mint, &vault_authority(), 777);
    set_token_account(&mut env.svm, &to, &mint, &owner.pubkey(), 0);
    let rescue = rescue_ix(&env, &owner.pubkey(), stray, to, mint, 777);
    send(&mut env.svm, &[rescue], &owner, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &to), 777);
}

#[test]
fn rebalance_withdraw_needs_operator_and_unpaused_vault() {
    let mut env = setup();
    let guardian = env.guardian.insecure_clone();
    let operator = env.operator.insecure_clone();
    let withdraw = |signer: &Pubkey, env: &Env| {
        ix(
            rfq_vault::instruction::WithdrawForRebalance { amount: 1_000 }.data(),
            rfq_vault::accounts::WithdrawForRebalance {
                operator: *signer,
                config: config(),
                guard: guard(),
                vault_authority: vault_authority(),
                vault_usdc: vault_usdc(env),
                destination: env.rebalance_destination,
                usdc_mint: env.usdc,
                token_program: TOKEN_PROGRAM_ID,
            }
            .to_account_metas(None),
        )
    };
    let by_guardian = withdraw(&guardian.pubkey(), &env);
    assert!(send(&mut env.svm, &[by_guardian], &guardian, &[]).is_err());

    send(
        &mut env.svm,
        &[pause_ix(&guardian.pubkey(), false)],
        &guardian,
        &[],
    )
    .unwrap();
    let paused = withdraw(&operator.pubkey(), &env);
    assert!(send(&mut env.svm, &[paused], &operator, &[])
        .unwrap_err()
        .contains("Paused"));
}

#[test]
fn only_the_proposed_owner_can_accept() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let proposed = Keypair::new();
    let (stranger, _) = user(&mut env, 0);
    let propose = rfq_vault::instruction::ProposeOwner {
        new_owner: proposed.pubkey(),
    }
    .data();
    send(
        &mut env.svm,
        &[owner_ix(propose, &owner.pubkey())],
        &owner,
        &[],
    )
    .unwrap();
    let accept = ix(
        rfq_vault::instruction::AcceptOwner {}.data(),
        rfq_vault::accounts::AcceptOwner {
            pending_owner: stranger.pubkey(),
            config: config(),
        }
        .to_account_metas(None),
    );
    assert!(send(&mut env.svm, &[accept], &stranger, &[]).is_err());
}

#[test]
fn solver_cannot_be_set_to_the_zero_address() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let update = rfq_vault::instruction::SetConfig {
        update: ConfigUpdate {
            solver: Some([0u8; 20]),
            ..Default::default()
        },
    }
    .data();
    assert!(send(
        &mut env.svm,
        &[owner_ix(update, &owner.pubkey())],
        &owner,
        &[]
    )
    .is_err());
}

// ---------------------------------------------------------------- integrator sponsorship

#[test]
fn integrator_can_pay_fees_for_a_users_deposit() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 1_000_000);
    let sponsor = Keypair::new();
    env.svm.airdrop(&sponsor.pubkey(), 1_000_000_000).unwrap();
    let user_sol = env.svm.get_balance(&user.pubkey()).unwrap();

    let deposit = deposit_ix(&env, &user.pubkey(), fresh_quote(80), 1_000_000, None);
    send(&mut env.svm, &[deposit], &sponsor, &[&user]).unwrap();
    assert_eq!(token_balance(&env.svm, &user_usdc), 0);
    assert_eq!(
        env.svm.get_balance(&user.pubkey()).unwrap(),
        user_sol,
        "user paid no SOL"
    );
}

#[test]
fn integrator_can_pay_fees_for_a_swap_deposit() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let sponsor = Keypair::new();
    env.svm.airdrop(&sponsor.pubkey(), 1_000_000_000).unwrap();
    let id = fresh_quote(81);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 100_000),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 100_000),
        end_swap_deposit_ix(&env, id),
    ];
    send(&mut env.svm, &ixs, &sponsor, &[&user]).unwrap();
}

#[test]
fn integrator_can_deposit_its_own_usdc_for_a_user_quote() {
    let mut env = setup();
    let (integrator, integrator_usdc) = user(&mut env, 1_000_000);
    let deposit = deposit_ix(&env, &integrator.pubkey(), fresh_quote(82), 1_000_000, None);
    send(&mut env.svm, &[deposit], &integrator, &[]).unwrap();
    assert_eq!(token_balance(&env.svm, &integrator_usdc), 0);
}

#[test]
fn pre_created_vault_ata_does_not_block_initialize() {
    let mut svm = LiteSVM::new();
    let bytes = include_bytes!(concat!(
        env!("CARGO_TARGET_TMPDIR"),
        "/../deploy/rfq_vault.so"
    ));
    svm.add_program(rfq_vault::ID, bytes).unwrap();
    let mut env = Env {
        owner: Keypair::new(),
        executor: Keypair::new(),
        guardian: Keypair::new(),
        operator: Keypair::new(),
        solver: SigningKey::from_slice(&[7u8; 32]).unwrap(),
        usdc: Pubkey::new_unique(),
        output_mint: Pubkey::new_unique(),
        rebalance_destination: Pubkey::new_unique(),
        svm,
    };
    let griefer = Keypair::new();
    env.svm.airdrop(&griefer.pubkey(), 10_000_000_000).unwrap();
    env.svm
        .airdrop(&env.owner.pubkey(), 10_000_000_000)
        .unwrap();
    let usdc = env.usdc;
    set_mint(&mut env.svm, &usdc, &Pubkey::new_unique());
    set_upgrade_authority(&mut env.svm, &env.owner.pubkey());

    let create = anchor_spl::associated_token::spl_associated_token_account::instruction::create_associated_token_account_idempotent(
        &griefer.pubkey(),
        &vault_authority(),
        &usdc,
        &TOKEN_PROGRAM_ID,
    );
    send(&mut env.svm, &[create], &griefer, &[]).unwrap();

    let init = initialize_ix(&env, &env.owner.pubkey());
    let owner = env.owner.insecure_clone();
    let result = send(&mut env.svm, &[init], &owner, &[]);
    println!(
        "initialize after griefer ATA: {:?}",
        result.as_ref().map(|_| "ok")
    );
    assert!(result.is_ok(), "pre-created vault ATA blocked initialize");
}

#[test]
fn high_s_signatures_are_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(90);
    let signature = malleate(fulfil_signature(&env, &id, 1_000, &receiver));
    let ix_ = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, signature);
    let err = send(&mut env.svm, &[ix_], &executor, &[]).unwrap_err();
    assert!(err.contains("InvalidSignature"), "{err}");
}

#[test]
fn prefunded_marker_does_not_block_fulfil_and_duplicate_close_fails() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let (griefer, _) = user(&mut env, 0);
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(91);
    let fund = system_instruction::transfer(&griefer.pubkey(), &marker(&id), 5_000_000);
    send(&mut env.svm, &[fund], &griefer, &[]).unwrap();
    let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
    send(&mut env.svm, &[ix_], &executor, &[]).unwrap();
    assert_eq!(marker_state(&env.svm, &id), Some(MARKER_FULFILLED));

    set_clock(&mut env.svm, NOW + 9 * DAY);
    let close = close_markers_ix(&executor.pubkey(), &[marker(&id), marker(&id)]);
    assert!(send(&mut env.svm, &[close], &executor, &[]).is_err());
}

// ================================================================ audit fixes

fn send_meta(
    svm: &mut LiteSVM,
    ixs: &[Instruction],
    payer: &Keypair,
    signers: &[&Keypair],
) -> litesvm::types::TransactionMetadata {
    svm.expire_blockhash();
    let message = Message::new_with_blockhash(ixs, Some(&payer.pubkey()), &svm.latest_blockhash());
    let mut all: Vec<&Keypair> = vec![payer];
    all.extend_from_slice(signers);
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(message), &all).unwrap();
    svm.send_transaction(tx).unwrap()
}

/// Anchor `emit_cpi` events in a transaction: (event discriminator, borsh payload).
fn emitted_events(meta: &litesvm::types::TransactionMetadata) -> Vec<(Vec<u8>, Vec<u8>)> {
    meta.inner_instructions
        .iter()
        .flatten()
        .filter(|inner| {
            inner
                .instruction
                .data
                .starts_with(anchor_lang::event::EVENT_IX_TAG_LE)
        })
        .map(|inner| {
            let data = &inner.instruction.data[8..];
            (data[..8].to_vec(), data[8..].to_vec())
        })
        .collect()
}

fn find_event<T: anchor_lang::Discriminator + anchor_lang::AnchorDeserialize>(
    meta: &litesvm::types::TransactionMetadata,
) -> T {
    let (_, payload) = emitted_events(meta)
        .into_iter()
        .find(|(discriminator, _)| discriminator.as_slice() == T::DISCRIMINATOR)
        .expect("event not emitted");
    T::deserialize(&mut payload.as_slice()).unwrap()
}

#[test]
fn signature_from_another_deployment_salt_is_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let id = fresh_quote(100);
    let devnet_salt = [4u8; 32];
    let hash = message_hash(
        &config(),
        &devnet_salt,
        ACTION_FULFIL,
        &id,
        &[&1_000u64.to_le_bytes(), receiver.as_ref()],
    );
    let digest =
        solana_keccak_hasher::hashv(&[b"\x19Ethereum Signed Message:\n32", &hash]).to_bytes();
    let (signature, recovery_id) = env.solver.sign_prehash_recoverable(&digest).unwrap();
    let mut bytes = [0u8; 65];
    bytes[..64].copy_from_slice(&signature.to_bytes());
    bytes[64] = 27 + recovery_id.to_byte();
    let attempt = fulfil_ix(&env, &executor.pubkey(), id, 1_000, &receiver, bytes);
    assert!(send(&mut env.svm, &[attempt], &executor, &[])
        .unwrap_err()
        .contains("InvalidSignature"));
}

#[test]
fn rescue_cannot_run_inside_a_swap_deposit() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let (user, _) = user(&mut env, 0);
    let stray = Pubkey::new_unique();
    let mint = env.usdc;
    set_token_account(&mut env.svm, &stray, &mint, &vault_authority(), 700_000);
    let id = fresh_quote(101);
    let vault = vault_usdc(&env);
    // Owner moves vault USDC back into the vault while a user's swap deposit is being measured.
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        rescue_ix(&env, &owner.pubkey(), stray, vault, env.usdc, 700_000),
        end_swap_deposit_ix(&env, id),
    ];
    let err = send(&mut env.svm, &ixs, &user, &[&owner]).unwrap_err();
    assert!(err.contains("SwapInProgress"), "{err}");
}

#[test]
fn rebalance_withdraw_cannot_run_inside_a_swap_deposit() {
    let mut env = setup();
    let operator = env.operator.insecure_clone();
    let (user, _) = user(&mut env, 0);
    let id = fresh_quote(102);
    let withdraw = ix(
        rfq_vault::instruction::WithdrawForRebalance { amount: 1_000 }.data(),
        rfq_vault::accounts::WithdrawForRebalance {
            operator: operator.pubkey(),
            config: config(),
            guard: guard(),
            vault_authority: vault_authority(),
            vault_usdc: vault_usdc(&env),
            destination: env.rebalance_destination,
            usdc_mint: env.usdc,
            token_program: TOKEN_PROGRAM_ID,
        }
        .to_account_metas(None),
    );
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        withdraw,
        end_swap_deposit_ix(&env, id),
    ];
    let err = send(&mut env.svm, &ixs, &user, &[&operator]).unwrap_err();
    assert!(err.contains("SwapInProgress"), "{err}");
}

#[test]
fn payouts_to_the_vault_or_an_executor_are_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    for (salt, receiver) in [(103u8, executor.pubkey()), (104, vault_authority())] {
        let id = fresh_quote(salt);
        let ix_ = signed_fulfil(&env, &executor.pubkey(), id, 1_000, &receiver);
        let err = send(&mut env.svm, &[ix_], &executor, &[]).unwrap_err();
        assert!(
            err.contains("InvalidReceiver") || err.contains("ConstraintDuplicateMutableAccount"),
            "{err}"
        );
        let ix_ = signed_refund(&env, &executor.pubkey(), id, 1_000, &receiver);
        let err = send(&mut env.svm, &[ix_], &executor, &[]).unwrap_err();
        assert!(
            err.contains("InvalidReceiver") || err.contains("ConstraintDuplicateMutableAccount"),
            "{err}"
        );
    }
}

#[test]
fn swap_fulfil_to_the_executor_is_rejected() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let s = SwapFulfil {
        quote_id: fresh_quote(105),
        usdc_amount: 100_000,
        output_mint: env.usdc,
        min_output: 1,
        receiver: executor.pubkey(),
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        end_swap_fulfil_ix(&ata(&executor.pubkey(), &env.usdc), s.quote_id),
    ];
    assert!(send(&mut env.svm, &ixs, &executor, &[])
        .unwrap_err()
        .contains("InvalidReceiver"));
}

#[test]
fn initialize_rejects_unset_solver_salt_or_rent_receiver() {
    for case in 0..3 {
        let mut svm = LiteSVM::new();
        let bytes = include_bytes!(concat!(
            env!("CARGO_TARGET_TMPDIR"),
            "/../deploy/rfq_vault.so"
        ));
        svm.add_program(rfq_vault::ID, bytes).unwrap();
        let mut env = Env {
            owner: Keypair::new(),
            executor: Keypair::new(),
            guardian: Keypair::new(),
            operator: Keypair::new(),
            solver: SigningKey::from_slice(&[7u8; 32]).unwrap(),
            usdc: Pubkey::new_unique(),
            output_mint: Pubkey::new_unique(),
            rebalance_destination: Pubkey::new_unique(),
            svm,
        };
        env.svm
            .airdrop(&env.owner.pubkey(), 10_000_000_000)
            .unwrap();
        let usdc = env.usdc;
        set_mint(&mut env.svm, &usdc, &Pubkey::new_unique());
        set_upgrade_authority(&mut env.svm, &env.owner.pubkey());

        let mut init = initialize_ix(&env, &env.owner.pubkey());
        let mut params = InitializeParams {
            solver: eth_address(&env.solver),
            domain_salt: DOMAIN_SALT,
            executors: [
                env.executor.pubkey(),
                Pubkey::default(),
                Pubkey::default(),
                Pubkey::default(),
            ],
            guardian: env.guardian.pubkey(),
            operator: env.operator.pubkey(),
            rebalance_destination: env.rebalance_destination,
            rent_receiver: env.executor.pubkey(),
        };
        match case {
            0 => params.solver = [0u8; 20],
            1 => params.domain_salt = [0u8; 32],
            _ => params.rent_receiver = Pubkey::default(),
        }
        init.data = rfq_vault::instruction::Initialize { params }.data();
        let owner = env.owner.insecure_clone();
        let err = send(&mut env.svm, &[init], &owner, &[]).unwrap_err();
        assert!(err.contains("InvalidConfig"), "case {case}: {err}");
    }
}

#[test]
fn rent_receiver_cannot_be_unset() {
    let mut env = setup();
    let owner = env.owner.insecure_clone();
    let update = rfq_vault::instruction::SetConfig {
        update: ConfigUpdate {
            rent_receiver: Some(Pubkey::default()),
            ..Default::default()
        },
    }
    .data();
    assert!(send(
        &mut env.svm,
        &[owner_ix(update, &owner.pubkey())],
        &owner,
        &[]
    )
    .unwrap_err()
    .contains("InvalidConfig"));
}

#[test]
fn deposit_event_carries_quote_amount_depositor_and_fee() {
    let mut env = setup();
    let (user, _) = user(&mut env, 1_000_000);
    let fee_account = Pubkey::new_unique();
    let usdc = env.usdc;
    set_token_account(&mut env.svm, &fee_account, &usdc, &Pubkey::new_unique(), 0);
    let id = fresh_quote(106);
    let deposit = deposit_ix(
        &env,
        &user.pubkey(),
        id,
        900_000,
        Some((fee_account, 100_000)),
    );
    let meta = send_meta(&mut env.svm, &[deposit], &user, &[]);
    let event: rfq_vault::events::Deposited = find_event(&meta);
    assert_eq!(event.quote_id, id);
    assert_eq!(event.amount, 900_000);
    assert_eq!(event.depositor, user.pubkey());
    assert_eq!(event.fee_amount, 100_000);
    assert_eq!(event.fee_receiver, fee_account);
    assert!(!event.swapped);
}

#[test]
fn swap_deposit_event_reports_the_measured_amount() {
    let mut env = setup();
    let (user, user_usdc) = user(&mut env, 500_000);
    let id = fresh_quote(107);
    let vault = vault_usdc(&env);
    let ixs = [
        begin_swap_deposit_ix(&env, &user.pubkey(), id, 1),
        token_transfer_ix(&user_usdc, &vault, &user.pubkey(), 123_456),
        end_swap_deposit_ix(&env, id),
    ];
    let meta = send_meta(&mut env.svm, &ixs, &user, &[]);
    let event: rfq_vault::events::Deposited = find_event(&meta);
    assert_eq!(event.amount, 123_456);
    assert_eq!(event.depositor, user.pubkey());
    assert!(event.swapped);
}

#[test]
fn swap_fulfil_event_reports_usdc_spent_and_output_received() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let executor_output = fund_executor_output(&mut env, 10_000_000);
    let receiver_output = ata(&receiver, &env.output_mint);
    let mint = env.output_mint;
    set_token_account(&mut env.svm, &receiver_output, &mint, &receiver, 0);
    let s = SwapFulfil {
        quote_id: fresh_quote(108),
        usdc_amount: 100_000,
        output_mint: env.output_mint,
        min_output: 900_000,
        receiver,
    };
    let signature = sign_swap_fulfil(&env, &s);
    let ixs = [
        begin_swap_fulfil_ix(&env, &executor.pubkey(), &s, signature),
        token_transfer_ix(
            &executor_output,
            &receiver_output,
            &executor.pubkey(),
            950_000,
        ),
        end_swap_fulfil_ix(&receiver_output, s.quote_id),
    ];
    let meta = send_meta(&mut env.svm, &ixs, &executor, &[]);
    let event: rfq_vault::events::SwapFulfilled = find_event(&meta);
    assert_eq!(event.quote_id, s.quote_id);
    assert_eq!(event.usdc_amount, 100_000);
    assert_eq!(event.executor, executor.pubkey());
    assert_eq!(event.mint, env.output_mint);
    assert_eq!(event.amount, 950_000);
    assert_eq!(event.receiver, receiver);
}

#[test]
fn fulfil_and_refund_events_identify_quote_amount_and_receiver() {
    let mut env = setup();
    let executor = env.executor.insecure_clone();
    let receiver = Pubkey::new_unique();
    let (a, b, c) = (fresh_quote(109), fresh_quote(110), fresh_quote(111));

    let ix_ = signed_fulfil(&env, &executor.pubkey(), a, 7, &receiver);
    let meta = send_meta(&mut env.svm, &[ix_], &executor, &[]);
    let fulfilled: rfq_vault::events::Fulfilled = find_event(&meta);
    assert_eq!(
        (
            fulfilled.quote_id,
            fulfilled.amount,
            fulfilled.receiver,
            fulfilled.mint
        ),
        (a, 7, receiver, env.usdc)
    );

    let ix_ = signed_refund(&env, &executor.pubkey(), b, 8, &receiver);
    let meta = send_meta(&mut env.svm, &[ix_], &executor, &[]);
    let refunded: rfq_vault::events::Refunded = find_event(&meta);
    assert_eq!(
        (refunded.quote_id, refunded.amount, refunded.receiver),
        (b, 8, receiver)
    );

    let ix_ = signed_mark(&env, &executor.pubkey(), c);
    let meta = send_meta(&mut env.svm, &[ix_], &executor, &[]);
    let marked: rfq_vault::events::MarkedForRefund = find_event(&meta);
    assert_eq!(marked.quote_id, c);
}
