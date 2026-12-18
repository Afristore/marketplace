// ─────────────────────────────────────────────────────────────
// lib/network.ts — which Stellar network a wallet is on (#1377, #1383)
// ─────────────────────────────────────────────────────────────

/** Network passphrases this app recognises. */
export const NETWORK_PASSPHRASES = {
  public: "Public Global Stellar Network ; September 2015",
  testnet: "Test SDF Network ; September 2015",
  futurenet: "Test SDF Future Network ; October 2022",
} as const;

export type KnownNetwork = keyof typeof NETWORK_PASSPHRASES;

/** What the UI may display. `unknown` means the app cannot verify the network. */
export type DisplayNetwork = KnownNetwork | "unknown";

/**
 * Maps a passphrase to a network by exact match. A substring check is not safe:
 * the Futurenet passphrase contains "Test SDF", so substring matching labels it testnet.
 */
export function networkFromPassphrase(
  passphrase: string | null | undefined,
): DisplayNetwork {
  if (!passphrase) return "unknown";
  for (const [name, value] of Object.entries(NETWORK_PASSPHRASES)) {
    if (value === passphrase) return name as KnownNetwork;
  }
  return "unknown";
}

export interface NetworkStatus {
  /** The network the wallet is on, or `unknown` when it cannot be verified. */
  network: DisplayNetwork;
  /** The network the app is configured for, or `unknown` when unrecognised. */
  expected: DisplayNetwork;
  /** True when the wallet's network is known. */
  verified: boolean;
  /** True only when both networks are known and differ. Unknown is never reported as wrong. */
  isWrongNetwork: boolean;
}

/**
 * Derives what to show and whether to warn. The displayed network comes from the
 * wallet's passphrase, never from the app's default, so a disconnected wallet shows
 * `unknown` instead of a network it may not be on.
 */
export function resolveNetworkStatus({
  walletPassphrase,
  expectedPassphrase,
}: {
  walletPassphrase: string | null | undefined;
  expectedPassphrase: string | null | undefined;
}): NetworkStatus {
  const network = networkFromPassphrase(walletPassphrase);
  const expected = networkFromPassphrase(expectedPassphrase);
  const verified = network !== "unknown";
  return {
    network,
    expected,
    verified,
    isWrongNetwork: verified && expected !== "unknown" && network !== expected,
  };
}

/** Returned by `switchNetwork` so callers can show why nothing changed. */
export interface NetworkSwitchResult {
  applied: boolean;
  reason?: string;
}
