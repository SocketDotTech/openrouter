/**
 * Per-chain Circle CCTP v2 config for CctpClaimExecutor deployment.
 */
import { CHAIN_IDS } from '../e2e/config';
import {
  CCTP_CLAIM_EXECUTOR_CREATE3_SALT,
  CCTP_CLAIM_EXECUTOR_CREATE3_SALT_TEXT,
  CCTP_EURC_CLAIM_EXECUTOR_CREATE3_SALT,
  CCTP_EURC_CLAIM_EXECUTOR_CREATE3_SALT_TEXT,
} from './create3';

export const CCTP_MESSAGE_TRANSMITTER =
  '0x81D40F21F12A8F0E3252Bccb954D722d4c464B64';

export type CctpClaimExecutorChainConfig = {
  chainId: number;
  usdcAddress: string;
  messageTransmitter: string;
};

export const CCTP_CLAIM_EXECUTOR_CHAIN_CONFIG: Record<number, CctpClaimExecutorChainConfig> = {
  [CHAIN_IDS.ETHEREUM]: {
    chainId: CHAIN_IDS.ETHEREUM,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48',
  },
  [CHAIN_IDS.AVALANCHE]: {
    chainId: CHAIN_IDS.AVALANCHE,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xB97EF9Ef8734C71904D8002F8b6Bc66Dd9c48a6E',
  },
  [CHAIN_IDS.BASE]: {
    chainId: CHAIN_IDS.BASE,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913',
  },
  [CHAIN_IDS.LINEA]: {
    chainId: CHAIN_IDS.LINEA,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x176211869ca2b568f2a7d4ee941e073a821ee1ff',
  },
  [CHAIN_IDS.ARBITRUM]: {
    chainId: CHAIN_IDS.ARBITRUM,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xaf88d065e77c8cc2239327c5edb3a432268e5831',
  },
  [CHAIN_IDS.SONIC]: {
    chainId: CHAIN_IDS.SONIC,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x29219dd400f2Bf60E5a23d13Be72B486D4038894',
  },
  [CHAIN_IDS.WORLDCHAIN]: {
    chainId: CHAIN_IDS.WORLDCHAIN,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x79A02482A880bCE3F13e09Da970dC34db4CD24d1',
  },
  [CHAIN_IDS.OPTIMISM]: {
    chainId: CHAIN_IDS.OPTIMISM,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x0b2c639c533813f4aa9d7837caf62653d097ff85',
  },
  [CHAIN_IDS.UNICHAIN]: {
    chainId: CHAIN_IDS.UNICHAIN,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x078D782b760474a361dDA0AF3839290b0EF57AD6',
  },
  [CHAIN_IDS.POLYGON]: {
    chainId: CHAIN_IDS.POLYGON,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x3c499c542cef5e3811e1192ce70d8cc03d5c3359',
  },
  [CHAIN_IDS.SEI]: {
    chainId: CHAIN_IDS.SEI,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xe15fC38F6D8c56aF07bbCBe3BAf5708A2Bf42392',
  },
  [CHAIN_IDS.HYPEREVM]: {
    chainId: CHAIN_IDS.HYPEREVM,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xb88339CB7199b77E23DB6E890353E22632Ba630f',
  },
  [CHAIN_IDS.PLUME]: {
    chainId: CHAIN_IDS.PLUME,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x222365EF19F7947e5484218551B56bb3965Aa7aF',
  },
  [CHAIN_IDS.INK]: {
    chainId: CHAIN_IDS.INK,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x2D270e6886d130D724215A266106e6832161EAEd',
  },
  [CHAIN_IDS.MONAD]: {
    chainId: CHAIN_IDS.MONAD,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x754704Bc059F8C67012fEd69BC8A327a5aafb603',
  },
  [CHAIN_IDS.ARC]: {
    chainId: CHAIN_IDS.ARC,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x3600000000000000000000000000000000000000',
  },
  [CHAIN_IDS.INJECTIVE]: {
    chainId: CHAIN_IDS.INJECTIVE,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0xa00C59fF5a080D2b954d0c75e46E22a0c371235a',
  },
  [CHAIN_IDS.PLASMA]: {
    chainId: CHAIN_IDS.PLASMA,
    messageTransmitter: CCTP_MESSAGE_TRANSMITTER,
    usdcAddress: '0x2d661C89D812261039AF9764eceaAee884f5F67F',
  },
};

export const CCTP_CLAIM_EXECUTOR_CHAIN_IDS = Object.keys(CCTP_CLAIM_EXECUTOR_CHAIN_CONFIG).map(
  (id) => Number(id),
);

/**
 * Circle EURC on chains where Circle's non-USDC CCTP layer has EURC enabled
 * (GET https://iris-api.circle.com/v2/cctpx/tokens). The same CctpClaimExecutor
 * bytecode is deployed with EURC as its immutable token, so the relay fee is
 * taken in EURC exactly like the USDC instance.
 */
export const CCTP_EURC_ADDRESSES: Record<number, string> = {
  [CHAIN_IDS.ETHEREUM]: '0x1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c',
  [CHAIN_IDS.AVALANCHE]: '0xC891EB4cbdEFf6e073e859e987815Ed1505c2ACD',
  [CHAIN_IDS.BASE]: '0x60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42',
  [CHAIN_IDS.WORLDCHAIN]: '0x1C60ba0A0eD1019e8Eb035E6daF4155A5cE2380B',
  [CHAIN_IDS.INK]: '0x7956dB5b0e49d12CF9f1216BBb8f60e2D719A63f',
  [CHAIN_IDS.ARC]: '0xbEf5f6d51CB62b58e6A8f77868681825C6fe21c1',
};

export type CctpClaimExecutorToken = 'USDC' | 'EURC';

export type CctpClaimExecutorDeployment = {
  token: CctpClaimExecutorToken;
  saltText: string;
  salt: string;
  /** Key in deployments/<stage>/addresses/<network>.json */
  addressKey: 'CctpClaimExecutor' | 'CctpClaimExecutorEURC';
  chains: Record<number, CctpClaimExecutorChainConfig>;
};

/** Selects the executor instance from env `CCTP_CLAIM_EXECUTOR_TOKEN` (default USDC). */
export function resolveCctpClaimExecutorDeployment(): CctpClaimExecutorDeployment {
  const token = (process.env.CCTP_CLAIM_EXECUTOR_TOKEN?.trim().toUpperCase() ||
    'USDC') as CctpClaimExecutorToken;

  if (token === 'USDC') {
    return {
      token,
      saltText: CCTP_CLAIM_EXECUTOR_CREATE3_SALT_TEXT,
      salt: CCTP_CLAIM_EXECUTOR_CREATE3_SALT,
      addressKey: 'CctpClaimExecutor',
      chains: CCTP_CLAIM_EXECUTOR_CHAIN_CONFIG,
    };
  }

  if (token === 'EURC') {
    const chains = Object.fromEntries(
      Object.entries(CCTP_EURC_ADDRESSES).map(([chainId, eurc]) => [
        chainId,
        { chainId: Number(chainId), messageTransmitter: CCTP_MESSAGE_TRANSMITTER, usdcAddress: eurc },
      ]),
    );
    return {
      token,
      saltText: CCTP_EURC_CLAIM_EXECUTOR_CREATE3_SALT_TEXT,
      salt: CCTP_EURC_CLAIM_EXECUTOR_CREATE3_SALT,
      addressKey: 'CctpClaimExecutorEURC',
      chains,
    };
  }

  throw new Error(`Unsupported CCTP_CLAIM_EXECUTOR_TOKEN: ${token}`);
}
