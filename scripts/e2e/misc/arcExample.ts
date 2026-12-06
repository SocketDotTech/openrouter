export async function fetchOpenRouterQuote(chainId: number, amount: string) {
  // Placeholder implementation: assume 0.99 of amount as minReceived.
  const min = (BigInt(amount) * 99n) / 100n;
  return { minReceived: min.toString() };
}