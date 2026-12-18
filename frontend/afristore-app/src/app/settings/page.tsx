// ─────────────────────────────────────────────────────────────
// app/settings/page.tsx — Settings Page for Wallet/Network Preferences
// ─────────────────────────────────────────────────────────────

"use client";

import { useState, useEffect } from "react";
import { useRouter } from "next/navigation";
import { useWalletContext } from "@/context/WalletContext";
import {
  getWalletPreferences,
  putWalletPreferences,
} from "@/lib/indexer";
import {
  Settings,
  Wallet,
  Network,
  Shield,
  Globe,
  Bell,
  Eye,
  EyeOff,
  Save,
  RefreshCw,
  Check,
  X,
  AlertTriangle,
  Info,
  ExternalLink,
} from "lucide-react";
import { useTranslation } from "@/lib/i18n/useTranslation";

const SETTINGS_KEY = "afristore_settings";

interface SettingsState {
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

const defaultSettings: SettingsState = {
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

function loadSettings(): SettingsState {
  if (typeof window === "undefined") return defaultSettings;
  try {
    const stored = localStorage.getItem(SETTINGS_KEY);
    return stored ? { ...defaultSettings, ...JSON.parse(stored) } : defaultSettings;
  } catch {
    return defaultSettings;
  }
}

function saveSettings(s: SettingsState) {
  if (typeof window === "undefined") return;
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
  } catch {
    // localStorage may be full or unavailable
  }
}

export default function SettingsPage() {
  const router = useRouter();
  const {
    publicKey,
    isConnected,
    isWrongNetwork,
    disconnect,
    network,
    switchNetwork,
  } = useWalletContext();

  const { t, i18n } = useTranslation();

  const [settings, setSettings] = useState<SettingsState>(loadSettings);
  const [prefsLoaded, setPrefsLoaded] = useState(false);

  useEffect(() => {
    if (network) {
      setSettings((prev) => ({ ...prev, preferredNetwork: network }));
    }
  }, [network]);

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
        setSettings((prev) => ({
          ...prev,
          ...(prefs.theme != null && prefs.theme !== ""
            ? { theme: String(prefs.theme) }
            : {}),
          ...(prefs.currency != null && prefs.currency !== ""
            ? { currency: String(prefs.currency) }
            : {}),
          ...(typeof prefs.priceAlerts === "boolean"
            ? { priceAlerts: prefs.priceAlerts }
            : {}),
        }));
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

  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  const handleSave = async () => {
    setSaving(true);
    setSaved(false);
    setSaveError(null);
    try {
      // Persist to localStorage immediately as an optimistic cache.
      saveSettings(settings);

      // Sync the subset of settings the indexer persists when a wallet is connected.
      if (publicKey) {
        await putWalletPreferences(publicKey, {
          theme: settings.theme,
          currency: settings.currency,
          priceAlerts: settings.priceAlerts,
        });
      }

      await new Promise((resolve) => setTimeout(resolve, 300));
      setSaved(true);
      setTimeout(() => setSaved(false), 2000);
    } catch {
      setSaveError("Settings could not be saved. Please try again.");
    } finally {
      setSaving(false);
    }
  };

  const [networkNotice, setNetworkNotice] = useState<string | null>(null);

  // Only record the preference once the switch applies. Otherwise the UI would show a network
  // the wallet is not on (#1377).
  const handleNetworkSwitch = async (newNetwork: string) => {
    setNetworkNotice(null);
    const result = await switchNetwork(newNetwork);
    if (result.applied) {
      setSettings((prev) => ({ ...prev, preferredNetwork: newNetwork }));
    } else {
      setNetworkNotice(result.reason ?? "The network was not changed.");
    }
  };

  const networks = [
    {
      id: "public",
      name: t("stellarPublicNetwork"),
      description: t("stellarPublicDesc"),
    },
    {
      id: "testnet",
      name: t("stellarTestnet"),
      description: t("stellarTestnetDesc"),
    },
    {
      id: "futurenet",
      name: t("stellarFuturenet"),
      description: t("stellarFuturenetDesc"),
    },
  ];

  const currencies = [
    { code: "XLM", name: "Stellar Lumens" },
    { code: "USDC", name: "USD Coin" },
    { code: "EUR", name: "Euro" },
    { code: "NGN", name: "Nigerian Naira" },
  ];

  const languages = [
    { code: "en", name: t("english") },
    { code: "es", name: t("spanish") },
    { code: "fr", name: t("french") },
    { code: "pt", name: t("portuguese") },
    { code: "sw", name: t("swahili") },
  ];

  if (!isConnected) {
    return (
      <div className="min-h-screen bg-midnight-950 pt-24">
        <div className="mx-auto max-w-4xl px-4 sm:px-6">
          <div className="text-center py-20">
            <Wallet className="mx-auto h-16 w-16 text-brand-400 mb-4" />
            <h1 className="text-2xl font-bold text-white mb-2">
              {t("connectYourWallet")}
            </h1>
            <p className="text-gray-400 mb-6">
              {t("connectWalletDesc")}
            </p>
            <button
              onClick={() => router.push("/")}
              className="inline-flex items-center gap-2 rounded-xl bg-brand-500 px-6 py-3 text-sm font-semibold text-white shadow-lg shadow-brand-500/25 hover:bg-brand-600"
            >
              {t("connectWalletBtn")}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      className="min-h-screen bg-midnight-950 pt-24"
      data-prefs-loaded={prefsLoaded ? "true" : "false"}
    >
      <div className="mx-auto max-w-4xl px-4 sm:px-6">
        {/* Header */}
        <div className="mb-8">
          <div className="flex items-center gap-3 mb-2">
            <Settings className="h-6 w-6 text-brand-400" />
            <h1 className="text-3xl font-bold text-white">{t("settings")}</h1>
          </div>
          <p className="text-gray-400">
            {t("managePreferences")}
          </p>
        </div>

        {/* Network Status Card */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center justify-between mb-4">
            <div className="flex items-center gap-3">
              <Network className="h-5 w-5 text-brand-400" />
              <h2 className="text-lg font-semibold text-white">
                {t("networkStatus")}
              </h2>
            </div>
            {isWrongNetwork && (
              <span className="flex items-center gap-1.5 px-3 py-1 rounded-full bg-terracotta-500/20 border border-terracotta-500/30 text-xs font-semibold text-terracotta-400">
                <AlertTriangle className="h-3 w-3" />
                {t("wrongNetwork")}
              </span>
            )}
          </div>

          {networkNotice && (
            <p role="status" className="mb-4 text-sm text-terracotta-400">
              {networkNotice}
            </p>
          )}

          <div className="space-y-4">
            <div>
              <label className="block text-sm font-medium text-gray-300 mb-2">
                {t("currentNetwork")}
              </label>
              <div className="grid grid-cols-1 gap-2">
                {networks.map((net) => (
                  <button
                    key={net.id}
                    onClick={() => handleNetworkSwitch(net.id)}
                    className={`flex items-center justify-between p-3 rounded-lg border transition-all ${
                      network === net.id
                        ? "bg-brand-500/10 border-brand-500/30 text-brand-400"
                        : "bg-white/5 border-white/10 text-gray-300 hover:bg-white/10"
                    }`}
                  >
                    <div className="text-left">
                      <div className="font-medium">{net.name}</div>
                      <div className="text-xs opacity-70">
                        {net.description}
                      </div>
                    </div>
                    {network === net.id && <Check className="h-4 w-4" />}
                  </button>
                ))}
              </div>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">
                  {t("autoSwitchNetwork")}
                </div>
                <div className="text-xs text-gray-400">
                  {t("autoSwitchDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle auto-switch network"
                aria-pressed={settings.autoSwitchNetwork}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    autoSwitchNetwork: !prev.autoSwitchNetwork,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.autoSwitchNetwork ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.autoSwitchNetwork
                      ? "translate-x-6"
                      : "translate-x-1"
                  }`}
                />
              </button>
            </div>
          </div>
        </div>

        {/* Wallet Settings */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center gap-3 mb-4">
            <Wallet className="h-5 w-5 text-brand-400" />
            <h2 className="text-lg font-semibold text-white">
              {t("walletSettings")}
            </h2>
          </div>

          <div className="space-y-4">
            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">{t("showBalance")}</div>
                <div className="text-xs text-gray-400">
                  {t("showBalanceDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle show balance"
                aria-pressed={settings.showBalance}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    showBalance: !prev.showBalance,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.showBalance ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.showBalance ? "translate-x-6" : "translate-x-1"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">
                  {t("transactionHistory")}
                </div>
                <div className="text-xs text-gray-400">
                  {t("transactionHistoryDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle transaction history"
                aria-pressed={settings.showTransactionHistory}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    showTransactionHistory: !prev.showTransactionHistory,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.showTransactionHistory
                    ? "bg-brand-500"
                    : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.showTransactionHistory
                      ? "translate-x-6"
                      : "translate-x-1"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">
                  {t("confirmTransactions")}
                </div>
                <div className="text-xs text-gray-400">
                  {t("confirmTransactionsDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle confirm transactions"
                aria-pressed={settings.confirmTransactions}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    confirmTransactions: !prev.confirmTransactions,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.confirmTransactions ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.confirmTransactions
                      ? "translate-x-6"
                      : "translate-x-1"
                  }`}
                />
              </button>
            </div>
          </div>
        </div>

        {/* Notification Settings */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center gap-3 mb-4">
            <Bell className="h-5 w-5 text-brand-400" />
            <h2 className="text-lg font-semibold text-white">{t("notifications")}</h2>
          </div>

          <div className="space-y-4">
            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">{t("priceAlerts")}</div>
                <div className="text-xs text-gray-400">
                  {t("priceAlertsDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle price alerts"
                aria-pressed={settings.priceAlerts}
                data-testid="price-alerts-toggle"
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    priceAlerts: !prev.priceAlerts,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.priceAlerts ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.priceAlerts ? "translate-x-6" : "translate-x-1"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">{t("offerUpdates")}</div>
                <div className="text-xs text-gray-400">
                  {t("offerUpdatesDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle offer updates"
                aria-pressed={settings.offerUpdates}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    offerUpdates: !prev.offerUpdates,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.offerUpdates ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.offerUpdates ? "translate-x-6" : "translate-x-1"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">{t("auctionEndings")}</div>
                <div className="text-xs text-gray-400">
                  {t("auctionEndingsDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle auction endings"
                aria-pressed={settings.auctionEndings}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    auctionEndings: !prev.auctionEndings,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.auctionEndings ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.auctionEndings ? "translate-x-6" : "translate-x-1"
                  }`}
                />
              </button>
            </div>
          </div>
        </div>

        {/* Display Settings */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center gap-3 mb-4">
            <Eye className="h-5 w-5 text-brand-400" />
            <h2 className="text-lg font-semibold text-white">
              {t("displayPreferences")}
            </h2>
          </div>

          <div className="space-y-4">
            <div>
              <label className="block text-sm font-medium text-gray-300 mb-2">
                {t("language")}
              </label>
              <select
                aria-label="Language"
                value={settings.language}
                onChange={(e) => {
                  setSettings((prev) => ({ ...prev, language: e.target.value }));
                  i18n.changeLanguage(e.target.value);
                }}
                className="w-full px-3 py-2 bg-white/5 border border-white/10 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-brand-500"
              >
                {languages.map((lang) => (
                  <option key={lang.code} value={lang.code}>
                    {lang.name}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label className="block text-sm font-medium text-gray-300 mb-2">
                {t("displayCurrency")}
              </label>
              <select
                aria-label="Display Currency"
                value={settings.currency}
                data-testid="currency-select"
                onChange={(e) =>
                  setSettings((prev) => ({ ...prev, currency: e.target.value }))
                }
                className="w-full px-3 py-2 bg-white/5 border border-white/10 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-brand-500"
              >
                {currencies.map((curr) => (
                  <option key={curr.code} value={curr.code}>
                    {curr.code} - {curr.name}
                  </option>
                ))}
              </select>
            </div>
          </div>
        </div>

        {/* Privacy Settings */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center gap-3 mb-4">
            <Shield className="h-5 w-5 text-brand-400" />
            <h2 className="text-lg font-semibold text-white">{t("privacy")}</h2>
          </div>

          <div className="space-y-4">
            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">{t("publicProfile")}</div>
                <div className="text-xs text-gray-400">
                  {t("publicProfileDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle public profile"
                aria-pressed={settings.showProfilePublicly}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    showProfilePublicly: !prev.showProfilePublicly,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.showProfilePublicly ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.showProfilePublicly
                      ? "translate-x-6"
                      : "translate-x-1"
                  }`}
                />
              </button>
            </div>

            <div className="flex items-center justify-between p-3 rounded-lg bg-white/5 border border-white/10">
              <div>
                <div className="font-medium text-white">
                  {t("shareActivityData")}
                </div>
                <div className="text-xs text-gray-400">
                  {t("shareActivityDataDesc")}
                </div>
              </div>
              <button
                aria-label="Toggle share activity data"
                aria-pressed={settings.shareActivityData}
                onClick={() =>
                  setSettings((prev) => ({
                    ...prev,
                    shareActivityData: !prev.shareActivityData,
                  }))
                }
                className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                  settings.shareActivityData ? "bg-brand-500" : "bg-gray-600"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    settings.shareActivityData
                      ? "translate-x-6"
                      : "translate-x-1"
                  }`}
                />
              </button>
            </div>
          </div>
        </div>

        {/* Wallet Info */}
        <div className="bg-midnight-900 rounded-xl border border-white/5 p-6 mb-6">
          <div className="flex items-center gap-3 mb-4">
            <Info className="h-5 w-5 text-brand-400" />
            <h2 className="text-lg font-semibold text-white">
              {t("walletInfo")}
            </h2>
          </div>

          <div className="space-y-3">
            <div className="flex justify-between items-center p-3 bg-white/5 rounded-lg">
              <span className="text-sm text-gray-400">{t("walletAddress")}</span>
              <span className="text-sm font-mono text-white">
                {publicKey?.slice(0, 8)}…{publicKey?.slice(-8)}
              </span>
            </div>
            <div className="flex justify-between items-center p-3 bg-white/5 rounded-lg">
              <span className="text-sm text-gray-400">{t("connectionStatus")}</span>
              <span className="text-sm font-medium text-mint-400">
                {t("connected")}
              </span>
            </div>
            <div className="flex justify-between items-center p-3 bg-white/5 rounded-lg">
              <span className="text-sm text-gray-400">{t("network")}</span>
              <span className="text-sm font-medium text-white capitalize">
                {network}
              </span>
            </div>
          </div>
        </div>

        {/* Action Buttons */}
        {saveError && (
          <div
            role="alert"
            className="mb-4 rounded-xl border border-terracotta-500/30 bg-terracotta-500/10 px-4 py-3 text-sm font-medium text-terracotta-300"
          >
            {saveError}
          </div>
        )}

        <div className="flex flex-col sm:flex-row gap-4">
          <button
            onClick={handleSave}
            disabled={saving}
            className="flex items-center justify-center gap-2 flex-1 rounded-xl bg-brand-500 px-6 py-3 text-sm font-semibold text-white shadow-lg shadow-brand-500/25 hover:bg-brand-600 disabled:opacity-50 disabled:cursor-not-allowed transition-all"
          >
            {saving ? (
              <>
                <RefreshCw className="h-4 w-4 animate-spin" />
                {t("saving")}
              </>
            ) : saved ? (
              <>
                <Check className="h-4 w-4" />
                {t("saved")}
              </>
            ) : (
              <>
                <Save className="h-4 w-4" />
                {t("saveSettings")}
              </>
            )}
          </button>

          <button
            onClick={disconnect}
            className="flex items-center justify-center gap-2 px-6 py-3 rounded-xl border border-terracotta-500/30 bg-terracotta-500/10 text-sm font-semibold text-terracotta-400 hover:bg-terracotta-500/20 transition-all"
          >
            <X className="h-4 w-4" />
            {t("disconnectWallet")}
          </button>
        </div>
      </div>
    </div>
  );
}
