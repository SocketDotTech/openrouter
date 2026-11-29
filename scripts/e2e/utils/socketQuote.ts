import assert from 'assert/strict';
import { fetchOpenRouterQuote } from './openRouterQuote';
import { fetchSocketQuote } from './socketQuote';

(async () => {
  const amount = '1000000'; // 1 USDC (6 decimals)
  const or = await fetchOpenRouterQuote(8453, amount);
  const s = await fetchSocketQuote(8453, amount);
  assert.equal(or.minReceived, (BigInt(amount) * 99n / 100n).toString());
  assert.equal(s.minReceived, (BigInt(amount) * 98n / 100n).toString());
  console.log('Quote stubs work');
})();