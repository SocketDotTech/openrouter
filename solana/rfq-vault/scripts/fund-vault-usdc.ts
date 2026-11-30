/**
 * Swap SOL from the deployer into exactly N USDC delivered straight to the vault's USDC account.
 * Uses Jupiter's ExactOut quote with `destinationTokenAccount` = vault USDC ATA, so it is one tx
 * and the USDC never sits in the deployer.
 *
 *   SOLANA_RPC_URL=... npx tsx fund-vault-usdc.ts            # quote only, sends nothing
 *   SOLANA_RPC_URL=... npx tsx fund-vault-usdc.ts --execute  # asks you to type "yes", then swaps
 *
 * Options: --usdc 50 (default 50), --slippage-bps 50 (default 50).
 */
import { createInterface } from 'readline/promises';

import { getAccount } from '@solana/spl-token';
import { LAMPORTS_PER_SOL, VersionedTransaction } from '@solana/web3.js';

import { accounts, connection, loadKeypair, USDC_MINT } from './lib';

const JUPITER = process.env.JUPITER_API_URL ?? 'https://lite-api.jup.ag/swap/v1';
const WSOL = 'So11111111111111111111111111111111111111112';

const arg = (name: string, fallback: string) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : fallback;
};

async function main() {
  const usdc = Number(arg('--usdc', '50'));
  const slippageBps = Number(arg('--slippage-bps', '50'));
  const execute = process.argv.includes('--execute');
  if (!(usdc > 0 && usdc <= 1000)) throw new Error('--usdc must be between 0 and 1000');

  const conn = connection();
  const payer = loadKeypair('deployer');
  const vaultUsdc = accounts().vaultUsdc;
  const amountOut = Math.round(usdc * 1e6);

  const quoteUrl =
    `${JUPITER}/quote?inputMint=${WSOL}&outputMint=${USDC_MINT.toBase58()}` +
    `&amount=${amountOut}&swapMode=ExactOut&slippageBps=${slippageBps}`;
  const quote = await (await fetch(quoteUrl)).json();
  if (!quote.inAmount) throw new Error(`no quote: ${JSON.stringify(quote)}`);

  const solIn = Number(quote.inAmount) / LAMPORTS_PER_SOL;
  const solMax = Number(quote.otherAmountThreshold) / LAMPORTS_PER_SOL;
  const balance = (await conn.getBalance(payer.publicKey)) / LAMPORTS_PER_SOL;
  const before = (await getAccount(conn, vaultUsdc)).amount;
  console.log({
    payer: payer.publicKey.toBase58(),
    payerSol: balance,
    vaultUsdcAccount: vaultUsdc.toBase58(),
    vaultUsdcBefore: Number(before) / 1e6,
    usdcOut: usdc,
    solIn,
    solMaxWithSlippage: solMax,
    route: quote.routePlan?.map((r: { swapInfo: { label: string } }) => r.swapInfo.label).join(' -> '),
  });
  if (solMax + 0.01 > balance) throw new Error('deployer does not have enough SOL for this swap');
  if (!execute) return console.log('quote only; re-run with --execute to swap');

  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`Swap up to ${solMax} SOL for ${usdc} USDC into the vault? Type "yes": `);
  rl.close();
  if (answer.trim() !== 'yes') return console.log('cancelled');

  const swap = await (
    await fetch(`${JUPITER}/swap`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        quoteResponse: quote,
        userPublicKey: payer.publicKey.toBase58(),
        destinationTokenAccount: vaultUsdc.toBase58(),
        wrapAndUnwrapSol: true,
        dynamicComputeUnitLimit: true,
        prioritizationFeeLamports: 'auto',
      }),
    })
  ).json();
  if (!swap.swapTransaction) throw new Error(`no swap tx: ${JSON.stringify(swap)}`);

  const tx = VersionedTransaction.deserialize(Buffer.from(swap.swapTransaction, 'base64'));
  tx.sign([payer]);
  const sim = await conn.simulateTransaction(tx);
  if (sim.value.err) throw new Error(`simulation failed: ${JSON.stringify(sim.value.err)}`);
  const sig = await conn.sendRawTransaction(tx.serialize(), { maxRetries: 5 });
  const { blockhash, lastValidBlockHeight } = { blockhash: tx.message.recentBlockhash, lastValidBlockHeight: swap.lastValidBlockHeight };
  const res = await conn.confirmTransaction({ signature: sig, blockhash, lastValidBlockHeight }, 'confirmed');
  if (res.value.err) throw new Error(`swap ${sig} failed: ${JSON.stringify(res.value.err)}`);
  const after = (await getAccount(conn, vaultUsdc)).amount;
  console.log({ signature: sig, vaultUsdcAfter: Number(after) / 1e6 });
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
