// ─────────────────────────────────────────────────────────────
// context/SettingsContext.tsx — Single owner of user settings
//
// Owns the "afristore_settings" schema, is the only writer of that
// localStorage key, and syncs the full preference payload to the indexer.
// ─────────────────────────────────────────────────────────────

"use client";

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  ReactNode,
} from "react";
import { getWalletPreferences, putWalletPreferences } from "@/lib/indexer";

export const SETTINGS_KEY = "afristore_settings";

export interface SettingsState {
  preferredNetwork: string;
  autoSwitchNetwork: boolean;
  showBalance: boolean;
  showTransactionHistory: boolean;
  confirmTransactions: boolean;
  priceAlerts: boolean;
  offerUpdates: boolean;
  auctionEndings: boolean;
  showProfilePublicly: boolean;
  shareActivityData: boolean;
  theme: string;
  language: string;
  currency: string;
}

export const defaultSettings: SettingsState = {
  preferredNetwork: "public",
  autoSwitchNetwork: true,
  showBalance: true,
  showTransactionHistory: true,
  confirmTransactions: true,
  priceAlerts: true,
  offerUpdates: true,
  auctionEndings: true,
  showProfilePublicly: true,
  shareActivityData: false,
  theme: "dark",
  language: "en",
  currency: "XLM",
};

export function loadSettings(): SettingsState {
  if (typeof window === "undefined") return defaultSettings;
  try {
    const stored = localStorage.getItem(SETTINGS_KEY);
    return stored
      ? { ...defaultSettings, ...JSON.parse(stored) }
      : defaultSettings;
  } catch {
    return defaultSettings;
  }
}

function writeSettings(s: SettingsState) {
  if (typeof window === "undefined") return;
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
  } catch {
    // localStorage may be full or unavailable
  }
}

/** Overlay the preference fields the indexer returned onto `base`. */
export function mergeIndexerPreferences(
  base: SettingsState,
  prefs: Awaited<ReturnType<typeof getWalletPreferences>>,
): SettingsState {
  const next = { ...base };
  if (typeof prefs.theme === "string" && prefs.theme) next.theme = prefs.theme;
  if (typeof prefs.currency === "string" && prefs.currency)
    next.currency = prefs.currency;
  if (typeof prefs.language === "string" && prefs.language)
    next.language = prefs.language;
  if (typeof prefs.priceAlerts === "boolean")
    next.priceAlerts = prefs.priceAlerts;
  if (typeof prefs.offerUpdates === "boolean")
    next.offerUpdates = prefs.offerUpdates;
  if (typeof prefs.auctionEndings === "boolean")
    next.auctionEndings = prefs.auctionEndings;
  return next;
}

export interface SettingsContextValue {
  settings: SettingsState;
  /** True once the indexer preferences for the connected wallet were applied. */
  prefsLoaded: boolean;
  /** Replace the settings, persist them to localStorage, and sync to the indexer. */
  saveSettings: (next: SettingsState) => Promise<void>;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

export function SettingsProvider({
  children,
  publicKey,
}: {
  children: ReactNode;
  publicKey: string | null;
}) {
  const [settings, setSettings] = useState<SettingsState>(loadSettings);
  const [prefsLoaded, setPrefsLoaded] = useState(false);

  // Load preferences from the indexer when the wallet connects (#481).
  useEffect(() => {
    if (!publicKey) {
      setPrefsLoaded(false);
      return;
    }
    let cancelled = false;
    (async () => {
      try {
        const prefs = await getWalletPreferences(publicKey);
        if (cancelled) return;
        setSettings((prev) => {
          const merged = mergeIndexerPreferences(prev, prefs);
          writeSettings(merged);
          return merged;
        });
      } catch {
        // Keep local/default settings when the indexer is unreachable.
      } finally {
        if (!cancelled) setPrefsLoaded(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [publicKey]);

  // Keep tabs in sync when another tab saves settings.
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key !== SETTINGS_KEY || !e.newValue) return;
      try {
        setSettings({ ...defaultSettings, ...JSON.parse(e.newValue) });
      } catch {
        // Ignore parse errors
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  const saveSettings = useCallback(
    async (next: SettingsState) => {
      setSettings(next);
      writeSettings(next);

      if (publicKey) {
        await putWalletPreferences(publicKey, {
          theme: next.theme,
          currency: next.currency,
          priceAlerts: next.priceAlerts,
          offerUpdates: next.offerUpdates,
          auctionEndings: next.auctionEndings,
          language: next.language,
        });
      }
    },
    [publicKey],
  );

  const value = useMemo(
    () => ({ settings, prefsLoaded, saveSettings }),
    [settings, prefsLoaded, saveSettings],
  );

  return (
    <SettingsContext.Provider value={value}>
      {children}
    </SettingsContext.Provider>
  );
}

/** Like `useSettings`, but returns null outside a provider (for shared components). */
export function useOptionalSettings(): SettingsContextValue | null {
  return useContext(SettingsContext);
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) {
    throw new Error("useSettings must be used inside <SettingsProvider>");
  }
  return ctx;
}
