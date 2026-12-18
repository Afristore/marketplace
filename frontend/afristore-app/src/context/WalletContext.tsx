"use client";

import {
  createContext,
  useContext,
  ReactNode,
  useMemo,
  useCallback,
} from "react";
import { useWallet, WalletState, WalletStatus } from "@/hooks/useWallet";
import {
  useMagicWallet,
  MagicWalletState,
  MagicWalletStatus,
} from "@/hooks/useMagicWallet";
import { isE2eMockChain } from "@/lib/e2e-chain-mock";
import { config } from "@/lib/config";
import {
  NETWORK_PASSPHRASES,
  resolveNetworkStatus,
  type NetworkSwitchResult,
} from "@/lib/network";
import {
  NotificationsProvider,
  useNotifications,
} from "./NotificationsContext";
import type { NotificationsState } from "./NotificationsContext";
import { SettingsProvider } from "./SettingsContext";

export type WalletType = "freighter" | "magic" | null;

export interface UnifiedWalletState {
  walletType: WalletType;
  publicKey: string | null;
  isConnected: boolean;
  isConnecting: boolean;
  isWrongNetwork: boolean;
  error: string | null;
  status: WalletStatus | "MAGIC_CONNECTED" | "DISCONNECTED";
  networkPassphrase: string | null;
  /** The verified network, or `unknown` when the wallet's network cannot be confirmed (#1377). */
  network: string;
  isInstalled: boolean;
  connect: () => Promise<void>;
  disconnect: () => void;
  refresh: () => Promise<void>;
  /**
   * Requests a network change. It does not change Freighter's network, because the
   * Freighter API can only read it; `applied` is false with a `reason` when nothing changed.
   */
  switchNetwork: (networkName: string) => Promise<NetworkSwitchResult>;
  freighter: WalletState;
  magic: MagicWalletState;
  notifications: NotificationsState;
}

const WalletContext = createContext<UnifiedWalletState | null>(null);

export function WalletProvider({ children }: { children: ReactNode }) {
  const freighter = useWallet();
  const magic = useMagicWallet();

  const walletType: WalletType = freighter.isConnected
    ? "freighter"
    : magic.isConnected
      ? "magic"
      : null;

  const publicKey = freighter.publicKey ?? magic.publicAddress ?? null;

  const status: UnifiedWalletState["status"] =
    freighter.isConnected ||
    (!magic.isConnected && freighter.status !== "DISCONNECTED")
      ? freighter.status
      : magic.isConnected
        ? "MAGIC_CONNECTED"
        : "DISCONNECTED";

  // Magic signs for the network its client is configured with, so its session passphrase
  // is the configured one. Freighter reports its own passphrase.
  const walletPassphrase = freighter.isConnected
    ? freighter.networkPassphrase
    : magic.isConnected
      ? magic.networkPassphrase
      : freighter.networkPassphrase;
  const networkStatus = resolveNetworkStatus({
    walletPassphrase,
    expectedPassphrase: config.networkPassphrase,
  });
  const network = networkStatus.network;
  const networkMismatch = networkStatus.isWrongNetwork;

  const switchNetwork = useCallback(
    async (networkName: string): Promise<NetworkSwitchResult> => {
      const passphrase =
        NETWORK_PASSPHRASES[networkName as keyof typeof NETWORK_PASSPHRASES];
      if (!passphrase) {
        return { applied: false, reason: `Unknown network "${networkName}".` };
      }

      if (isE2eMockChain()) {
        try {
          sessionStorage.setItem("e2e_network_passphrase", passphrase);
          window.location.reload();
          return { applied: true };
        } catch (err) {
          console.error("Failed to switch network:", err);
          return { applied: false, reason: "Could not switch the network in this browser." };
        }
      }

      // The app cannot change Freighter's network. Say so, and leave the state unchanged.
      return {
        applied: false,
        reason: `Switch Freighter to ${networkName} in the extension, then reconnect.`,
      };
    },
    [],
  );

  return (
    <SettingsProvider publicKey={publicKey}>
    <NotificationsProvider publicKey={publicKey}>
      <WalletContextInner
        freighter={freighter}
        magic={magic}
        walletType={walletType}
        publicKey={publicKey}
        status={status}
        network={network}
        networkMismatch={networkMismatch}
        switchNetwork={switchNetwork}
      >
        {children}
      </WalletContextInner>
    </NotificationsProvider>
    </SettingsProvider>
  );
}

function WalletContextInner({
  freighter,
  magic,
  walletType,
  publicKey,
  status,
  network,
  networkMismatch,
  switchNetwork,
  children,
}: {
  freighter: WalletState;
  magic: MagicWalletState;
  walletType: WalletType;
  publicKey: string | null;
  status: UnifiedWalletState["status"];
  network: string;
  networkMismatch: boolean;
  switchNetwork: (networkName: string) => Promise<NetworkSwitchResult>;
  children: ReactNode;
}) {
  const notifications = useNotifications();

  const value = useMemo(
    () => ({
      walletType,
      publicKey,
      isConnected: freighter.isConnected || magic.isConnected,
      isConnecting: freighter.isConnecting || magic.isConnecting,
      // A mismatch covers Magic as well as Freighter (#1383).
      isWrongNetwork:
        networkMismatch || (freighter.isConnected && freighter.isWrongNetwork),
      networkPassphrase: freighter.networkPassphrase,
      network,
      isInstalled: freighter.isInstalled,
      error: freighter.error ?? magic.error,
      status,
      connect: freighter.connect,
      disconnect: () => {
        // #1279: clear cached user state before disconnecting
        if (typeof window !== "undefined") {
          sessionStorage.removeItem("user_positions");
          sessionStorage.removeItem("user_balances");
          sessionStorage.removeItem("user_notifications");
        }
        if (walletType === "magic") {
          magic
            .logout()
            .catch((err) => console.error("Magic logout failed:", err));
        } else {
          freighter.disconnect();
        }
      },
      refresh: freighter.refresh,
      switchNetwork,
      freighter,
      magic,
      notifications,
    }),
    [
      walletType,
      publicKey,
      status,
      network,
      networkMismatch,
      switchNetwork,
      freighter,
      magic,
      notifications,
    ],
  );

  return (
    <WalletContext.Provider value={value}>{children}</WalletContext.Provider>
  );
}

export function useWalletContext(): UnifiedWalletState {
  const ctx = useContext(WalletContext);
  if (!ctx) {
    throw new Error("useWalletContext must be used inside <WalletProvider>");
  }
  return ctx;
}
