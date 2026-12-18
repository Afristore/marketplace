import { isValidContractId, isValidStellarAddress, validateConfig } from "@/lib/config";

const VALID_CONTRACT = "C" + "A".repeat(55);
const VALID_ACCOUNT = "G" + "B".repeat(55);

describe("isValidContractId", () => {
  it("accepts a 56-character C-prefixed StrKey", () => {
    expect(isValidContractId(VALID_CONTRACT)).toBe(true);
  });

  it("rejects an account address, a short value and a lowercase value", () => {
    expect(isValidContractId(VALID_ACCOUNT)).toBe(false);
    expect(isValidContractId("CABC")).toBe(false);
    expect(isValidContractId(VALID_CONTRACT.toLowerCase())).toBe(false);
  });
});

describe("isValidStellarAddress", () => {
  it("accepts account (G) and contract (C) addresses", () => {
    expect(isValidStellarAddress(VALID_ACCOUNT)).toBe(true);
    expect(isValidStellarAddress(VALID_CONTRACT)).toBe(true);
  });

  it("rejects other prefixes", () => {
    expect(isValidStellarAddress("X" + "A".repeat(55))).toBe(false);
  });
});

describe("validateConfig", () => {
  const original = { ...process.env };

  afterEach(() => {
    process.env = { ...original };
    jest.resetModules();
  });

  async function loadProblems(env: Record<string, string | undefined>): Promise<string[]> {
    process.env = { ...original, ...env };
    jest.resetModules();
    const mod = await import("@/lib/config");
    return mod.validateConfig();
  }

  it("reports a malformed staking contract ID instead of accepting it", async () => {
    const problems = await loadProblems({
      NEXT_PUBLIC_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_PINATA_GATEWAY: "https://gateway.pinata.cloud",
      NEXT_PUBLIC_STAKING_CONTRACT_ID: "not-a-contract",
    });
    expect(problems).toContain("NEXT_PUBLIC_STAKING_CONTRACT_ID is not a valid contract ID");
  });

  it("reports a splitter WASM hash that is not 64 hex characters", async () => {
    const problems = await loadProblems({
      NEXT_PUBLIC_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_PINATA_GATEWAY: "https://gateway.pinata.cloud",
      NEXT_PUBLIC_SPLITTER_WASM_HASH: "abc123",
    });
    expect(problems.some((p) => p.startsWith("NEXT_PUBLIC_SPLITTER_WASM_HASH"))).toBe(true);
  });

  it("reports a malformed USDC address", async () => {
    const problems = await loadProblems({
      NEXT_PUBLIC_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_PINATA_GATEWAY: "https://gateway.pinata.cloud",
      NEXT_PUBLIC_USDC_CONTRACT_ADDRESS: "USDC",
    });
    expect(problems.some((p) => p.startsWith("NEXT_PUBLIC_USDC_CONTRACT_ADDRESS"))).toBe(true);
  });

  it("does not require the optional staking, lending or USDC variables", async () => {
    const problems = await loadProblems({
      NEXT_PUBLIC_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_LAUNCHPAD_CONTRACT_ID: VALID_CONTRACT,
      NEXT_PUBLIC_PINATA_GATEWAY: "https://gateway.pinata.cloud",
      NEXT_PUBLIC_INDEXER_URL: "https://indexer.example.com",
    });
    expect(problems).toEqual([]);
  });
});
