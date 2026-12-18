// ─────────────────────────────────────────────────────────────
// lib/config.ts — centralised runtime configuration
// ─────────────────────────────────────────────────────────────

export const config = {
  contractId: process.env.NEXT_PUBLIC_CONTRACT_ID ?? "",
  launchpadContractId: process.env.NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID ?? "",
  stakingContractId: process.env.NEXT_PUBLIC_STAKING_CONTRACT_ID ?? "",
  lendingContractId: process.env.NEXT_PUBLIC_LENDING_CONTRACT_ID ?? "",
  splitterWasmHash:
    process.env.NEXT_PUBLIC_SPLITTER_WASM_HASH ?? "",
  usdcContractAddress:
    process.env.NEXT_PUBLIC_USDC_CONTRACT_ADDRESS ?? "",
  /** Base URL for the Afristore indexer HTTP API (no trailing slash). */
  indexerUrl: (
    process.env.NEXT_PUBLIC_INDEXER_URL ??
    (process.env.NODE_ENV === "production" ? "" : "http://localhost:4000")
  ).replace(/\/$/, ""),
  /** Base URL for the application (no trailing slash). */
  baseUrl: (
    process.env.NEXT_PUBLIC_BASE_URL ?? "http://localhost:3000"
  ).replace(/\/$/, ""),
  network: process.env.NEXT_PUBLIC_STELLAR_NETWORK ?? "testnet",
  rpcUrl:
    process.env.NEXT_PUBLIC_STELLAR_RPC_URL ??
    "https://soroban-testnet.stellar.org",
  horizonUrl:
    process.env.NEXT_PUBLIC_STELLAR_HORIZON_URL ??
    "https://horizon-testnet.stellar.org",
  networkPassphrase:
    process.env.NEXT_PUBLIC_STELLAR_NETWORK_PASSPHRASE ??
    "Test SDF Network ; September 2015",
  pinataGateway:
    process.env.NEXT_PUBLIC_PINATA_GATEWAY ?? "",
  isDevelopment: process.env.NODE_ENV === "development",
} as const;

/** Soroban contract IDs are StrKey-encoded: "C" followed by 55 base32 characters. */
const CONTRACT_ID_PATTERN = /^C[A-Z2-7]{55}$/;

/** Stellar account and asset-contract addresses share the same 56-character shape. */
const STELLAR_ADDRESS_PATTERN = /^[GC][A-Z2-7]{55}$/;

/** Returns true when `value` is a well-formed Soroban contract ID. */
export function isValidContractId(value: string): boolean {
  return CONTRACT_ID_PATTERN.test(value);
}

/** Returns true when `value` is a well-formed Stellar address (account or contract). */
export function isValidStellarAddress(value: string): boolean {
  return STELLAR_ADDRESS_PATTERN.test(value);
}

/**
 * Checks every contract and service variable the app reads, and returns the problems found.
 * Missing values and malformed IDs are both reported, so a typo is not mistaken for an
 * unconfigured feature.
 */
export function validateConfig(): string[] {
  const problems: string[] = [];

  const contractIds: Array<[string, string, boolean]> = [
    ["NEXT_PUBLIC_CONTRACT_ID", config.contractId, true],
    ["NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID", config.launchpadContractId, true],
    ["NEXT_PUBLIC_LENDING_CONTRACT_ID", config.lendingContractId, false],
    ["NEXT_PUBLIC_STAKING_CONTRACT_ID", config.stakingContractId, false],
  ];
  for (const [name, value, required] of contractIds) {
    if (!value) {
      if (required) problems.push(`${name} is missing`);
    } else if (!isValidContractId(value)) {
      problems.push(`${name} is not a valid contract ID`);
    }
  }

  if (config.usdcContractAddress && !isValidStellarAddress(config.usdcContractAddress)) {
    problems.push("NEXT_PUBLIC_USDC_CONTRACT_ADDRESS is not a valid Stellar address");
  }
  if (config.splitterWasmHash && !/^[0-9a-fA-F]{64}$/.test(config.splitterWasmHash)) {
    problems.push("NEXT_PUBLIC_SPLITTER_WASM_HASH must be a 64-character hex hash");
  }
  if (!config.pinataGateway) problems.push("NEXT_PUBLIC_PINATA_GATEWAY is missing");
  if (config.isDevelopment === false && !config.indexerUrl) {
    problems.push("NEXT_PUBLIC_INDEXER_URL is missing");
  }

  return problems;
}

export function assertConfig() {
  const problems = validateConfig();
  if (problems.length > 0) {
    console.warn(`[Afristore] Configuration problems: ${problems.join("; ")}`);
  }
}
