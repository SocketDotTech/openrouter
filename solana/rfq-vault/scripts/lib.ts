import { execFileSync } from 'child_process';
import { createHash } from 'crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'fs';
import { homedir, tmpdir } from 'os';
import { join } from 'path';

import { keccak_256 } from '@noble/hashes/sha3';
import { getAssociatedTokenAddressSync, TOKEN_PROGRAM_ID } from '@solana/spl-token';
import {
  ComputeBudgetProgram,
  Connection,
  Keypair,
  PublicKey,
  Transaction,
  TransactionInstruction,
} from '@solana/web3.js';

export const PROGRAM_ID = new PublicKey('RFQZUZRw2kkz88cxBQNQjfqPHFQTXhZYetEdZ5ctDnP');
export const USDC_MINT = new PublicKey('EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v');
export const BPF_UPGRADEABLE_LOADER = new PublicKey('BPFLoaderUpgradeab1e11111111111111111111111');
export const KEY_DIR = process.env.RFQ_VAULT_KEY_DIR ?? join(homedir(), '.config/solana/rfq-vault');
export const AWS_REGION = process.env.AWS_REGION ?? 'us-east-1';
export const PRIORITY_MICRO_LAMPORTS = Number(process.env.PRIORITY_MICRO_LAMPORTS ?? 50_000);

export function connection(): Connection {
  const url = process.env.SOLANA_RPC_URL;
  if (!url) throw new Error('SOLANA_RPC_URL is not set');
  return new Connection(url, 'confirmed');
}

export function loadKeypair(name: string): Keypair {
  const raw = JSON.parse(readFileSync(join(KEY_DIR, `${name}.json`), 'utf8')) as number[];
  return Keypair.fromSecretKey(Uint8Array.from(raw));
}

export function pda(seed: string): PublicKey {
  return PublicKey.findProgramAddressSync([Buffer.from(seed)], PROGRAM_ID)[0];
}

export const accounts = () => {
  const vaultAuthority = pda('vault');
  return {
    config: pda('config'),
    guard: pda('guard'),
    vaultAuthority,
    vaultUsdc: getAssociatedTokenAddressSync(USDC_MINT, vaultAuthority, true),
    programData: PublicKey.findProgramAddressSync([PROGRAM_ID.toBuffer()], BPF_UPGRADEABLE_LOADER)[0],
  };
};

export function discriminator(name: string): Buffer {
  return createHash('sha256').update(`global:${name}`).digest().subarray(0, 8);
}

export function ix(
  name: string,
  data: Buffer[],
  keys: { pubkey: PublicKey; isSigner?: boolean; isWritable?: boolean }[],
): TransactionInstruction {
  return new TransactionInstruction({
    programId: PROGRAM_ID,
    data: Buffer.concat([discriminator(name), ...data]),
    keys: keys.map((k) => ({ pubkey: k.pubkey, isSigner: !!k.isSigner, isWritable: !!k.isWritable })),
  });
}

/** Solana pubkey of an AWS KMS Ed25519 key (the last 32 bytes of its SPKI DER). */
export function kmsEd25519PublicKey(keyId: string): PublicKey {
  const der = Buffer.from(
    aws(['kms', 'get-public-key', '--key-id', keyId, '--query', 'PublicKey', '--output', 'text']).trim(),
    'base64',
  );
  return new PublicKey(der.subarray(der.length - 32));
}

/** Ethereum address of an AWS KMS secp256k1 key. */
export function kmsSecp256k1Address(keyId: string): Buffer {
  const der = Buffer.from(
    aws(['kms', 'get-public-key', '--key-id', keyId, '--query', 'PublicKey', '--output', 'text']).trim(),
    'base64',
  );
  const point = der.subarray(der.length - 65);
  const hex = Buffer.from(keccak_256(point.subarray(1))).toString('hex');
  return Buffer.from(hex.slice(-40), 'hex');
}

/** Signs a transaction message with an AWS KMS Ed25519 key (pure Ed25519, as Solana expects). */
export function kmsSign(tx: Transaction, keyId: string, signer: PublicKey): void {
  const dir = mkdtempSync(join(tmpdir(), 'rfq-kms-'));
  try {
    const file = join(dir, 'msg');
    writeFileSync(file, tx.serializeMessage());
    const signature = Buffer.from(
      aws([
        'kms', 'sign', '--key-id', keyId, '--message', `fileb://${file}`, '--message-type', 'RAW',
        '--signing-algorithm', 'ED25519_SHA_512', '--query', 'Signature', '--output', 'text',
      ]).trim(),
      'base64',
    );
    tx.addSignature(signer, signature);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export async function send(
  conn: Connection,
  instructions: TransactionInstruction[],
  feePayer: Keypair,
  opts: { signers?: Keypair[]; kms?: { keyId: string; pubkey: PublicKey }[]; dryRun?: boolean } = {},
): Promise<string> {
  const { blockhash, lastValidBlockHeight } = await conn.getLatestBlockhash('confirmed');
  const tx = new Transaction({ feePayer: feePayer.publicKey, blockhash, lastValidBlockHeight });
  tx.add(ComputeBudgetProgram.setComputeUnitPrice({ microLamports: PRIORITY_MICRO_LAMPORTS }));
  tx.add(...instructions);
  tx.partialSign(feePayer, ...(opts.signers ?? []));
  for (const k of opts.kms ?? []) kmsSign(tx, k.keyId, k.pubkey);
  if (!tx.verifySignatures()) throw new Error('transaction signatures do not verify');

  const sim = await conn.simulateTransaction(tx);
  if (sim.value.err) {
    console.error(sim.value.logs?.join('\n'));
    throw new Error(`simulation failed: ${JSON.stringify(sim.value.err)}`);
  }
  console.log(`simulation ok (${sim.value.unitsConsumed} CU)`);
  if (opts.dryRun) return 'dry-run';

  const sig = await conn.sendRawTransaction(tx.serialize(), { maxRetries: 10 });
  const res = await conn.confirmTransaction({ signature: sig, blockhash, lastValidBlockHeight }, 'confirmed');
  if (res.value.err) throw new Error(`transaction ${sig} failed: ${JSON.stringify(res.value.err)}`);
  return sig;
}

export type DecodedConfig = ReturnType<typeof decodeConfig>;

export function decodeConfig(data: Buffer) {
  let o = 8;
  const key = () => new PublicKey(data.subarray(o, (o += 32)));
  const bytes = (n: number) => data.subarray(o, (o += n));
  return {
    owner: key(),
    pendingOwner: key(),
    solver: `0x${bytes(20).toString('hex')}`,
    domainSalt: bytes(32).toString('hex'),
    executors: [key(), key(), key(), key()],
    guardian: key(),
    operator: key(),
    rebalanceDestination: key(),
    rentReceiver: key(),
    usdcMint: key(),
    paused: data[o++] === 1,
    depositsPaused: data[o++] === 1,
    bump: data[o++],
    vaultBump: data[o++],
  };
}

export const TOKEN_PROGRAM = TOKEN_PROGRAM_ID;

function aws(args: string[]): string {
  return execFileSync('aws', [...args, '--region', AWS_REGION], { encoding: 'utf8' });
}
