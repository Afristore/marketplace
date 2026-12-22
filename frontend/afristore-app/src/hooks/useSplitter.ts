"use client";

import { useState, useCallback, useEffect } from "react";
import {
  deployRoyaltySplitter,
  getSplitterRecipients,
  getPendingBalance,
  distributeRoyalties,
  type PendingBalance,
  type SplitterRecipient,
} from "@/lib/splitter";

export function useDeploySplitter(creatorPublicKey: string | null) {
  const [isDeploying, setIsDeploying] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const deploy = useCallback(
    async (recipients: SplitterRecipient[]): Promise<string | null> => {
      if (!creatorPublicKey) {
        setError("Wallet not connected");
        return null;
      }

      setIsDeploying(true);
      setError(null);

      try {
        const address = await deployRoyaltySplitter(
          creatorPublicKey,
          recipients,
        );
        return address;
      } catch (err: unknown) {
        const message =
          err instanceof Error ? err.message : "Deployment failed";
        setError(message);
        return null;
      } finally {
        setIsDeploying(false);
      }
    },
    [creatorPublicKey],
  );

  return { deploy, isDeploying, error };
}

export function useSplitterRecipients(
  contractId: string | null,
  publicKey: string | null,
) {
  const [recipients, setRecipients] = useState<SplitterRecipient[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    if (!contractId) return;
    setIsLoading(true);
    setError(null);
    try {
      const data = await getSplitterRecipients(contractId, publicKey || undefined);
      setRecipients(data);
    } catch (err: unknown) {
      setError(
        err instanceof Error ? err.message : "Failed to load recipients",
      );
    } finally {
      setIsLoading(false);
    }
  }, [contractId, publicKey]);

  return { recipients, isLoading, error, refresh };
}

export function usePendingBalance(
  contractId: string | null,
  publicKey: string | null,
) {
  const [balance, setBalance] = useState<PendingBalance | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // A balance belongs to one splitter: drop it when the address changes so it
  // is never shown, or distributed, against a different contract.
  useEffect(() => {
    setBalance(null);
    setError(null);
  }, [contractId]);

  const refresh = useCallback(async () => {
    if (!contractId) return;
    setIsLoading(true);
    setError(null);
    try {
      const data = await getPendingBalance(contractId, publicKey || undefined);
      setBalance(data);
    } catch (err: unknown) {
      setError(
        err instanceof Error ? err.message : "Failed to load balance",
      );
    } finally {
      setIsLoading(false);
    }
  }, [contractId, publicKey]);

  return { balance, isLoading, error, refresh };
}

export function useDistributeRoyalties(userPublicKey: string | null) {
  const [isDistributing, setIsDistributing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const distribute = useCallback(
    async (contractId: string, tokenAddress?: string): Promise<boolean> => {
      if (!userPublicKey) {
        setError("Wallet not connected");
        return false;
      }

      setIsDistributing(true);
      setError(null);

      try {
        await distributeRoyalties(userPublicKey, contractId, tokenAddress);
        return true;
      } catch (err: unknown) {
        const message =
          err instanceof Error ? err.message : "Distribution failed";
        setError(message);
        return false;
      } finally {
        setIsDistributing(false);
      }
    },
    [userPublicKey],
  );

  return { distribute, isDistributing, error };
}
