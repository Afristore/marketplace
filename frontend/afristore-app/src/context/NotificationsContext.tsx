// ─────────────────────────────────────────────────────────────
// context/NotificationsContext.tsx — Real-time notifications via SSE
// ─────────────────────────────────────────────────────────────

"use client";

import {
  createContext,
  useContext,
  useEffect,
  useState,
  useCallback,
  useMemo,
  useRef,
  ReactNode,
} from "react";
import { createWalletSSEConnection, WalletEvent } from "@/lib/indexer";
import { SettingsState, useSettings } from "@/context/SettingsContext";

// ─────────────────────────────────────────────────────────────
// Read-state persistence (per wallet) via localStorage
// ─────────────────────────────────────────────────────────────

const READ_IDS_KEY_PREFIX = "afristore_read_notifications:";

function getReadIds(publicKey: string): Set<string> {
  if (typeof window === "undefined") return new Set();
  try {
    const stored = localStorage.getItem(READ_IDS_KEY_PREFIX + publicKey);
    return stored ? new Set<string>(JSON.parse(stored)) : new Set();
  } catch {
    return new Set();
  }
}

function saveReadIds(publicKey: string, ids: Set<string>): void {
  if (typeof window === "undefined") return;
  try {
    localStorage.setItem(
      READ_IDS_KEY_PREFIX + publicKey,
      JSON.stringify([...ids]),
    );
  } catch {}
}

export interface NotificationsState {
  notifications: WalletEvent[];
  unreadCount: number;
  isConnected: boolean;
  isLoading: boolean;
  error: string | null;
  addNotification: (event: WalletEvent) => void;
  markAsRead: (eventId: string) => void;
  markAllAsRead: () => void;
  clearNotifications: () => void;
  removeNotification: (eventId: string) => void;
}

const NotificationsContext = createContext<NotificationsState | null>(null);

interface NotificationsProviderProps {
  children: ReactNode;
  publicKey: string | null;
}

/**
 * Determines if an event type should be filtered based on user preferences.
 */
function shouldFilterEvent(
  event: WalletEvent,
  settings: Pick<SettingsState, "priceAlerts" | "offerUpdates" | "auctionEndings">,
): boolean {
  switch (event.type) {
    case "PRICE_ALERT":
      return !settings.priceAlerts;
    case "OFFER_RECEIVED":
    case "OFFER_ACCEPTED":
    case "OFFER_REJECTED":
      return !settings.offerUpdates;
    case "AUCTION_ENDING":
    case "AUCTION_WON":
    case "AUCTION_OUTBID":
      return !settings.auctionEndings;
    default:
      // SALE, PURCHASE, ROYALTY are always shown
      return false;
  }
}

export function NotificationsProvider({
  children,
  publicKey,
}: NotificationsProviderProps) {
  const [notifications, setNotifications] = useState<WalletEvent[]>([]);
  const [isConnected, setIsConnected] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { settings: allSettings } = useSettings();
  // Narrow to the notification filters so unrelated settings (theme, language…)
  // don't tear down and re-open the SSE connection.
  const { priceAlerts, offerUpdates, auctionEndings } = allSettings;
  const settings = useMemo(
    () => ({ priceAlerts, offerUpdates, auctionEndings }),
    [priceAlerts, offerUpdates, auctionEndings],
  );

  const sseConnectionRef = useRef<{ close: () => void } | null>(null);

  // Fetch initial notifications from API
  useEffect(() => {
    if (!publicKey) {
      setNotifications([]);
      return;
    }

    let cancelled = false;
    const fetchInitial = async () => {
      setIsLoading(true);
      try {
        const res = await fetch(`/api/notifications?address=${publicKey}`);
        if (!res.ok) {
          if (!cancelled) setIsLoading(false);
          return;
        }
        const data = await res.json();
        if (cancelled) return;

        const list: WalletEvent[] = data.notifications || [];
        const readIds = getReadIds(publicKey);

        // Apply read status based on localStorage
        const processed = list.map((n) => ({
          ...n,
          read: n.read || readIds.has(n.id),
        }));

        setNotifications(processed);
      } catch (err) {
        console.error("Failed to load initial notifications:", err);
      } finally {
        if (!cancelled) {
          setIsLoading(false);
        }
      }
    };

    fetchInitial();

    return () => {
      cancelled = true;
    };
  }, [publicKey]);

  // Establish SSE connection when wallet is connected
  useEffect(() => {
    // Close existing connection if wallet disconnected
    if (!publicKey) {
      if (sseConnectionRef.current) {
        sseConnectionRef.current.close();
        sseConnectionRef.current = null;
      }
      setIsConnected(false);
      setError(null);
      return;
    }

    // Don't reconnect if already connected
    if (sseConnectionRef.current) {
      return;
    }

    const handleEvent = (event: WalletEvent) => {
      // Filter events based on user preferences
      if (shouldFilterEvent(event, settings)) {
        console.info("[Notifications] Filtered event:", event.type);
        return;
      }

      setNotifications((prev) => {
        // Avoid duplicates
        if (prev.some((n) => n.id === event.id)) {
          return prev;
        }

        const readIds = getReadIds(publicKey);
        const processedEvent = {
          ...event,
          read: event.read || readIds.has(event.id),
        };

        // Keep only last 100 notifications
        const updated = [processedEvent, ...prev].slice(0, 100);
        return updated;
      });
    };

    const handleError = () => {
      setError("Connection to notification stream lost. Reconnecting...");
    };

    sseConnectionRef.current = createWalletSSEConnection(
      publicKey,
      handleEvent,
      handleError,
    );
    setIsConnected(true);
    setError(null);

    return () => {
      if (sseConnectionRef.current) {
        sseConnectionRef.current.close();
        sseConnectionRef.current = null;
      }
      setIsConnected(false);
    };
  }, [publicKey, settings]);

  // Reconnect when settings change
  useEffect(() => {
    // Only reconnect if we have an active connection
    if (!publicKey || !sseConnectionRef.current) return;

    // Close and reconnect to apply new filters
    sseConnectionRef.current.close();
    sseConnectionRef.current = null;

    const handleEvent = (event: WalletEvent) => {
      if (shouldFilterEvent(event, settings)) {
        return;
      }

      setNotifications((prev) => {
        if (prev.some((n) => n.id === event.id)) {
          return prev;
        }

        const readIds = getReadIds(publicKey);
        const processedEvent = {
          ...event,
          read: event.read || readIds.has(event.id),
        };

        const updated = [processedEvent, ...prev].slice(0, 100);
        return updated;
      });
    };

    const handleError = () => {
      setError("Connection to notification stream lost. Reconnecting...");
    };

    sseConnectionRef.current = createWalletSSEConnection(
      publicKey,
      handleEvent,
      handleError,
    );
  }, [settings, publicKey]);

  const addNotification = useCallback(
    (event: WalletEvent) => {
      if (shouldFilterEvent(event, settings)) {
        return;
      }

      setNotifications((prev) => {
        if (prev.some((n) => n.id === event.id)) {
          return prev;
        }

        const readIds = getReadIds(publicKey!);
        const processedEvent = {
          ...event,
          read: event.read || readIds.has(event.id),
        };

        const updated = [processedEvent, ...prev].slice(0, 100);
        return updated;
      });
    },
    [settings, publicKey],
  );

  const markAsRead = useCallback(
    (eventId: string) => {
      if (!publicKey) return;
      setNotifications((prev) => {
        const updated = prev.map((n) =>
          n.id === eventId ? { ...n, read: true } : n,
        );
        const readIds = getReadIds(publicKey);
        readIds.add(eventId);
        saveReadIds(publicKey, readIds);
        return updated;
      });
    },
    [publicKey],
  );

  const markAllAsRead = useCallback(async () => {
    if (!publicKey) return;

    setNotifications((prev) => {
      const updated = prev.map((n) => ({ ...n, read: true }));
      const readIds = getReadIds(publicKey);
      prev.forEach((n) => readIds.add(n.id));
      saveReadIds(publicKey, readIds);
      return updated;
    });

    try {
      await fetch(`/api/notifications/read?address=${publicKey}`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
      });
    } catch (err) {
      console.error(
        "Failed to mark all notifications as read on backend:",
        err,
      );
    }
  }, [publicKey]);

  const clearNotifications = useCallback(() => {
    setNotifications([]);
  }, []);

  const removeNotification = useCallback((eventId: string) => {
    setNotifications((prev) => prev.filter((n) => n.id !== eventId));
  }, []);

  const unreadCount = notifications.filter((n) => !n.read).length;

  const value: NotificationsState = {
    notifications,
    unreadCount,
    isConnected,
    isLoading,
    error,
    addNotification,
    markAsRead,
    markAllAsRead,
    clearNotifications,
    removeNotification,
  };

  return (
    <NotificationsContext.Provider value={value}>
      {children}
    </NotificationsContext.Provider>
  );
}

export function useNotifications(): NotificationsState {
  const ctx = useContext(NotificationsContext);
  if (!ctx) {
    throw new Error(
      "useNotifications must be used inside <NotificationsProvider>",
    );
  }
  return ctx;
}
