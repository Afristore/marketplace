import {
  NETWORK_PASSPHRASES,
  networkFromPassphrase,
  resolveNetworkStatus,
} from "@/lib/network";

describe("networkFromPassphrase", () => {
  it("maps each known passphrase to its network", () => {
    expect(networkFromPassphrase(NETWORK_PASSPHRASES.public)).toBe("public");
    expect(networkFromPassphrase(NETWORK_PASSPHRASES.testnet)).toBe("testnet");
    expect(networkFromPassphrase(NETWORK_PASSPHRASES.futurenet)).toBe("futurenet");
  });

  it("does not label Futurenet as testnet, although its passphrase contains 'Test SDF'", () => {
    expect(networkFromPassphrase(NETWORK_PASSPHRASES.futurenet)).not.toBe("testnet");
  });

  it("returns unknown for a missing or unrecognised passphrase", () => {
    expect(networkFromPassphrase(null)).toBe("unknown");
    expect(networkFromPassphrase(undefined)).toBe("unknown");
    expect(networkFromPassphrase("")).toBe("unknown");
    expect(networkFromPassphrase("Some Private Network")).toBe("unknown");
  });
});

describe("resolveNetworkStatus", () => {
  const testnet = NETWORK_PASSPHRASES.testnet;
  const mainnet = NETWORK_PASSPHRASES.public;

  it("reports unknown and never a mismatch when the wallet is not connected", () => {
    const status = resolveNetworkStatus({ walletPassphrase: null, expectedPassphrase: testnet });
    expect(status.network).toBe("unknown");
    expect(status.verified).toBe(false);
    expect(status.isWrongNetwork).toBe(false);
  });

  it("flags a mismatch when the wallet is on a different network from the app", () => {
    const status = resolveNetworkStatus({ walletPassphrase: mainnet, expectedPassphrase: testnet });
    expect(status.network).toBe("public");
    expect(status.isWrongNetwork).toBe(true);
  });

  it("reports no mismatch when the wallet matches the app", () => {
    const status = resolveNetworkStatus({ walletPassphrase: testnet, expectedPassphrase: testnet });
    expect(status.verified).toBe(true);
    expect(status.isWrongNetwork).toBe(false);
  });

  it("does not report a mismatch when the app's own network is unrecognised", () => {
    const status = resolveNetworkStatus({
      walletPassphrase: testnet,
      expectedPassphrase: "Custom Network",
    });
    expect(status.expected).toBe("unknown");
    expect(status.isWrongNetwork).toBe(false);
  });
});
