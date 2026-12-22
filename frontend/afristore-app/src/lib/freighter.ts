// ─────────────────────────────────────────────────────────────
// lib/freighter.ts — Freighter browser wallet helpers
// ─────────────────────────────────────────────────────────────

import {
  getPublicKey,
  isConnected,
  signTransaction,
  setAllowed,
  getNetworkDetails,
} from "@stellar/freighter-api";
// signMessage may be missing from older freighter-api type defs
import * as freighterApi from "@stellar/freighter-api";

export interface FreighterAccount {
  publicKey: string;
  networkPassphrase: string;
}

/**
 * Returns true if the Freighter extension is installed in this browser.
 */
export async function isFreighterInstalled(): Promise<boolean> {
  if (typeof window !== "undefined") {
    if ((window as any).starlight || (window as any).freighter) {
      return true;
    }
  }

  try {
    const connected = await isConnected();
    if (typeof connected === "boolean") return connected;
    if (connected && typeof (connected as any).isConnected === "boolean") {
      return (connected as any).isConnected;
    }
    return !!connected;
  } catch {
    return false;
  }
}

// ── Connect wallet ────────────────────────────────────────────

/**
 * Requests access to Freighter and returns the public key + network.
 */
export async function connectFreighter(): Promise<FreighterAccount> {
  const allowed = await setAllowed();

  // Handle both boolean and { isAllowed: boolean }
  const isAllowed =
    typeof allowed === "boolean" ? allowed : (allowed as any)?.isAllowed;

  if (!isAllowed) {
    throw new Error("Freighter access was denied by the user.");
  }

  const publicKey = await getPublicKey();
  if (!publicKey || typeof publicKey !== "string") {
    const error = (publicKey as any)?.error;
    throw new Error(
      error
        ? `Freighter key error: ${error}`
        : "Failed to get public key from Freighter",
    );
  }

  const networkResult = await getNetworkDetails();
  if (!networkResult || (networkResult as any).error) {
    throw new Error(
      `Freighter network error: ${(networkResult as any)?.error || "Unknown error"}`,
    );
  }

  const networkPassphrase =
    (networkResult as any).networkPassphrase ??
    (networkResult as any).network_passphrase ??
    "";

  return {
    publicKey,
    networkPassphrase,
  };
}

// ── Sign a transaction XDR ────────────────────────────────────

export const FREIGHTER_SIGNING_TIMEOUT_MS = 90_000;

/**
 * Asks Freighter to sign a transaction XDR string.
 */
export async function signWithFreighter(
  txXdr: string,
  networkPassphrase: string,
): Promise<string> {
  let timeoutId: ReturnType<typeof setTimeout> | undefined;

  const signingPromise = (async () => {
    const result = await signTransaction(txXdr, { networkPassphrase });

    if (typeof result === "string") return result;

    if (result && (result as any).signedTxXdr) {
      return (result as any).signedTxXdr;
    }

    const error = (result as any)?.error;
    throw new Error(
      error
        ? `Freighter sign error: ${error}`
        : "Failed to sign transaction with Freighter",
    );
  })();

  const timeoutPromise = new Promise<never>((_, reject) => {
    timeoutId = setTimeout(() => {
      reject(
        new Error(
          "Signing request timed out. Please check your wallet and try again.",
        ),
      );
    }, FREIGHTER_SIGNING_TIMEOUT_MS);
  });

  try {
    return await Promise.race([signingPromise, timeoutPromise]);
  } finally {
    if (timeoutId !== undefined) {
      clearTimeout(timeoutId);
    }
  }
}

// ── Get connected public key ──────────────────────────────────

/**
 * Returns the currently connected public key, or null if not connected.
 */
export async function getConnectedPublicKey(): Promise<string | null> {
  try {
    const installed = await isFreighterInstalled();
    if (!installed) return null;

    const key = await getPublicKey();
    if (typeof key === "string") return key;
    if (key && (key as any).publicKey) return (key as any).publicKey;

    return null;
  } catch {
    return null;
  }
}

// ─── SEP-10-style signed challenge ───────────────────────────────────────────

export interface SignedWalletChallenge {
  challenge: string;
  signature: string;
}

/**
 * Builds a short-lived challenge bound to `publicKey` and signs it via Freighter.
 */
export async function signWalletChallenge(
  publicKey: string,
): Promise<SignedWalletChallenge> {
  const challenge = [
    "afristore-preferences-auth",
    `Address: ${publicKey}`,
    `Timestamp: ${Date.now()}`,
  ].join("\n");

  const signMessageFn = (freighterApi as { signMessage?: (msg: string, opts?: unknown) => Promise<unknown> }).signMessage;
  if (typeof signMessageFn !== "function") {
    throw new Error("Freighter signMessage is unavailable");
  }
  const result = await signMessageFn(challenge, {
    address: publicKey,
  });

  let signature: string | undefined;
  if (typeof result === "string") {
    signature = result;
  } else if (result && typeof result === "object") {
    const r = result as { signedMessage?: string; signature?: string; error?: string };
    signature = r.signedMessage ?? r.signature;
    if (!signature && r.error) {
      throw new Error(`Freighter sign error: ${r.error}`);
    }
  }
  if (!signature) {
    throw new Error("Freighter did not return a challenge signature");
  }

  return { challenge, signature };
}
