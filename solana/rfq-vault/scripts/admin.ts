/**
 * Solana RFQ vault admin.
 *
 *   SOLANA_RPC_URL=... npx tsx admin.ts <command> [--dry-run]
 *
 * Commands:
 *   status          Print the on-chain config, guard, vault balance and upgrade authority.
 *   initialize      One-time setup, signed by the deployer (the temporary upgrade authority).
 *   propose-owner   Deployer proposes the owner KMS key as the new owner.
 *   accept-owner    Owner KMS key accepts ownership (deployer pays the fee).
 *   upgrade <buf>   Upgrade from a buffer whose authority is the owner KMS key (owner KMS signs).
 *   close <to>      Close the program and send its rent to <to> (owner KMS signs). The program id
 *                   can never be reused. The program is deliberately never frozen so this stays possible.
 *
 * Keys: local keypairs in ~/.config/solana/rfq-vault (deployer, sponsor, guardian) and the
 * KMS keys alias/solana-rfq-vault-{owner,solver,operator}.
 */
import { readFileSync } from 'fs';
import { join } from 'path';

import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  createAssociatedTokenAccountIdempotentInstruction,
  getAssociatedTokenAddressSync,
} from '@solana/spl-token';
import {
  PublicKey,
  SystemProgram,
  SYSVAR_CLOCK_PUBKEY,
  SYSVAR_RENT_PUBKEY,
  TransactionInstruction,
} from '@solana/web3.js';

import {
  accounts,
  BPF_UPGRADEABLE_LOADER,
  connection,
  decodeConfig,
  ix,
  KEY_DIR,
  kmsEd25519PublicKey,
  kmsSecp256k1Address,
  loadKeypair,
  PROGRAM_ID,
  send,
  TOKEN_PROGRAM,
  USDC_MINT,
} from './lib';

const OWNER_KMS = 'alias/solana-rfq-vault-owner';
const SOLVER_KMS = 'alias/solana-rfq-vault-solver';
const OPERATOR_KMS = 'alias/solana-rfq-vault-operator';

const dryRun = process.argv.includes('--dry-run');

async function status() {
  const conn = connection();
  const a = accounts();
  const programData = await conn.getAccountInfo(a.programData);
  const upgradeAuthority =
    programData && programData.data[12] === 1 ? new PublicKey(programData.data.subarray(13, 45)).toBase58() : 'none (frozen)';
  console.log({ programId: PROGRAM_ID.toBase58(), programData: a.programData.toBase58(), upgradeAuthority, ...strings(a) });
  const config = await conn.getAccountInfo(a.config);
  if (!config) return console.log('config: not initialized');
  console.log('config:', strings(decodeConfig(config.data)));
  const guard = await conn.getAccountInfo(a.guard);
  console.log('guard state:', guard?.data[8]);
  const vault = await conn.getTokenAccountBalance(a.vaultUsdc).catch(() => null);
  console.log('vault USDC:', vault?.value.uiAmountString ?? 'missing');
}

async function initialize() {
  const conn = connection();
  const deployer = loadKeypair('deployer');
  const sponsor = loadKeypair('sponsor').publicKey;
  const guardian = loadKeypair('guardian').publicKey;
  const operator = kmsEd25519PublicKey(OPERATOR_KMS);
  const solver = kmsSecp256k1Address(SOLVER_KMS);
  const salt = Buffer.from(readFileSync(join(KEY_DIR, 'domain-salt.hex'), 'utf8').trim(), 'hex');
  if (salt.length !== 32) throw new Error('domain salt must be 32 bytes');
  const rebalanceDestination = getAssociatedTokenAddressSync(USDC_MINT, operator);
  const a = accounts();

  const executors = [sponsor, PublicKey.default, PublicKey.default, PublicKey.default];
  const params = Buffer.concat([
    solver,
    salt,
    ...executors.map((k) => k.toBuffer()),
    guardian.toBuffer(),
    operator.toBuffer(),
    rebalanceDestination.toBuffer(),
    sponsor.toBuffer(), // rent receiver
  ]);
  console.log('initialize with', {
    owner: deployer.publicKey.toBase58(),
    solver: `0x${solver.toString('hex')}`,
    executors: executors.map(String),
    guardian: guardian.toBase58(),
    operator: operator.toBase58(),
    rebalanceDestination: rebalanceDestination.toBase58(),
    rentReceiver: sponsor.toBase58(),
  });

  const sig = await send(
    conn,
    [
      createAssociatedTokenAccountIdempotentInstruction(deployer.publicKey, rebalanceDestination, operator, USDC_MINT),
      ix('initialize', [params], [
        { pubkey: deployer.publicKey, isSigner: true, isWritable: true },
        { pubkey: a.config, isWritable: true },
        { pubkey: a.guard, isWritable: true },
        { pubkey: a.vaultAuthority },
        { pubkey: a.vaultUsdc, isWritable: true },
        { pubkey: USDC_MINT },
        { pubkey: PROGRAM_ID },
        { pubkey: a.programData },
        { pubkey: TOKEN_PROGRAM },
        { pubkey: ASSOCIATED_TOKEN_PROGRAM_ID },
        { pubkey: SystemProgram.programId },
      ]),
    ],
    deployer,
    { dryRun },
  );
  console.log('initialize:', sig);
}

async function proposeOwner() {
  const deployer = loadKeypair('deployer');
  const owner = kmsEd25519PublicKey(OWNER_KMS);
  const sig = await send(
    connection(),
    [ix('propose_owner', [owner.toBuffer()], [
      { pubkey: deployer.publicKey, isSigner: true },
      { pubkey: accounts().config, isWritable: true },
    ])],
    deployer,
    { dryRun },
  );
  console.log(`propose_owner ${owner.toBase58()}:`, sig);
}

async function acceptOwner() {
  const deployer = loadKeypair('deployer');
  const owner = kmsEd25519PublicKey(OWNER_KMS);
  const sig = await send(
    connection(),
    [ix('accept_owner', [], [
      { pubkey: owner, isSigner: true },
      { pubkey: accounts().config, isWritable: true },
    ])],
    deployer,
    { kms: [{ keyId: OWNER_KMS, pubkey: owner }], dryRun },
  );
  console.log(`accept_owner ${owner.toBase58()}:`, sig);
}

function loaderIx(tag: number, keys: { pubkey: PublicKey; isSigner?: boolean; isWritable?: boolean }[]) {
  const data = Buffer.alloc(4);
  data.writeUInt32LE(tag);
  return new TransactionInstruction({
    programId: BPF_UPGRADEABLE_LOADER,
    data,
    keys: keys.map((k) => ({ pubkey: k.pubkey, isSigner: !!k.isSigner, isWritable: !!k.isWritable })),
  });
}

async function upgrade() {
  const buffer = new PublicKey(process.argv[3]);
  const deployer = loadKeypair('deployer');
  const owner = kmsEd25519PublicKey(OWNER_KMS);
  const sig = await send(
    connection(),
    [loaderIx(3, [
      { pubkey: accounts().programData, isWritable: true },
      { pubkey: PROGRAM_ID, isWritable: true },
      { pubkey: buffer, isWritable: true },
      { pubkey: deployer.publicKey, isWritable: true }, // buffer rent goes back to the deployer
      { pubkey: SYSVAR_RENT_PUBKEY },
      { pubkey: SYSVAR_CLOCK_PUBKEY },
      { pubkey: owner, isSigner: true },
    ])],
    deployer,
    { kms: [{ keyId: OWNER_KMS, pubkey: owner }], dryRun },
  );
  console.log(`upgrade from ${buffer.toBase58()}:`, sig);
}

async function close() {
  const recipient = new PublicKey(process.argv[3]);
  if (!process.argv.includes('--yes-close-forever')) {
    throw new Error('closing is irreversible and the program id can never be reused; pass --yes-close-forever');
  }
  const deployer = loadKeypair('deployer');
  const owner = kmsEd25519PublicKey(OWNER_KMS);
  const sig = await send(
    connection(),
    [loaderIx(5, [
      { pubkey: accounts().programData, isWritable: true },
      { pubkey: recipient, isWritable: true },
      { pubkey: owner, isSigner: true },
      { pubkey: PROGRAM_ID, isWritable: true },
    ])],
    deployer,
    { kms: [{ keyId: OWNER_KMS, pubkey: owner }], dryRun },
  );
  console.log(`close, rent to ${recipient.toBase58()}:`, sig);
}

function strings(o: object) {
  return JSON.parse(JSON.stringify(o, (_k, v) => (v instanceof PublicKey ? v.toBase58() : v)));
}

const commands: Record<string, () => Promise<void>> = {
  status,
  initialize,
  'propose-owner': proposeOwner,
  'accept-owner': acceptOwner,
  upgrade,
  close,
};

const command = commands[process.argv[2]];
if (!command) {
  console.error(`usage: admin.ts <${Object.keys(commands).join('|')}> [--dry-run]`);
  process.exit(1);
}
command().catch((e) => {
  console.error(e);
  process.exit(1);
});
