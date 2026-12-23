// ─────────────────────────────────────────────────────────────
// lib/indexer.ts — Afristore HTTP indexer client
// ─────────────────────────────────────────────────────────────

import axios, { AxiosError, isAxiosError } from "axios";
import { config } from "./config";
import { indexerApiUrl } from "./indexer-url";
import { cidToGatewayUrl } from "./ipfs";
import type { Listing, Auction, Offer } from "./contract";
import { signWalletChallenge } from "./freighter";

const DEFAULT_TIMEOUT_MS = 12_000;
const MAX_RETRIES = 3;
const RETRY_DELAY_MS = 500;

/** Rows requested per indexer page; matches the indexer's default limit. */
const INDEXER_PAGE_SIZE = 100;
/** The indexer caps `offset` at this value, so paging stops here. */
const INDEXER_MAX_OFFSET = 10_000;

export interface ActivityEvent {
  id: string;
  type: "PURCHASE" | "LISTED" | "CANCELLED" | "SALE" | "ROYALTY";
  listing_id: number;
  title: string;
  price: string;
  timestamp: number;
  from: string;
  to: string;
  tx_hash: string;
}

interface RoyaltyStatsResponse {
  totalEarned: string;
  payoutCount: number;
  lastPayout: number;
}

export interface IndexerCollectionRow {
  id: number;
  contractAddress: string;
  kind: string;
  creator: string;
  name: string | null;
  symbol: string | null;
  deployedAtLedger: number;
  createdAt?: string;
}

export interface CollectionFilter {
  kind?: string;
  creator?: string;
  page?: number;
  limit?: number;
}

/** Raw event row as returned by the indexer API and stored in Prisma. */
interface RawMarketplaceEvent {
  id: number;
  listingId?: string | null;
  eventType: string;
  actor: string;
  data: Record<string, unknown>;
  ledgerSequence: number;
  ledgerTimestamp?: string;
}

function sleep(ms: number) {
  return new Promise((r) => setTimeout(r, ms));
}

/** Unwrap list payloads: bare arrays or `{ items, total }` (or legacy keys). */
function unwrapItems(raw: unknown): unknown[] {
  if (Array.isArray(raw)) return raw;
  if (raw && typeof raw === "object") {
    const o = raw as Record<string, unknown>;
    for (const key of ["items", "offers", "listings", "auctions", "collections", "staked"]) {
      if (Array.isArray(o[key])) return o[key] as unknown[];
    }
  }
  return [];
}

function unwrapTotal(raw: unknown, fallback: number): number {
  if (raw && typeof raw === "object" && !Array.isArray(raw)) {
    const t = (raw as Record<string, unknown>).total;
    if (typeof t === "number" && Number.isFinite(t)) return t;
  }
  return fallback;
}

function isTransientAxiosError(e: unknown): boolean {
  if (!isAxiosError(e)) return false;
  if (e.code === "ECONNABORTED" || e.code === "ETIMEDOUT") return true;
  const s = e.response?.status;
  return s === undefined || s >= 500;
}

async function httpGet<T>(url: string): Promise<T> {
  const res = await axios.get<T>(url, {
    timeout: DEFAULT_TIMEOUT_MS,
    validateStatus: (s) => s < 400,
  });
  return res.data;
}

async function fetchWithRetry<T>(path: string): Promise<T> {
  const url = indexerApiUrl(path);
  let lastErr: unknown;
  for (let attempt = 0; attempt < MAX_RETRIES; attempt++) {
    try {
      return await httpGet<T>(url);
    } catch (e) {
      lastErr = e;
      const retry =
        attempt < MAX_RETRIES - 1 && isTransientAxiosError(e as AxiosError);
      if (!retry) {
        throw e instanceof Error ? e : new Error(String(e));
      }
      await sleep(RETRY_DELAY_MS * (attempt + 1));
    }
  }
  throw lastErr instanceof Error
    ? lastErr
    : new Error("Indexer request failed");
}

function isNonEmptyString(v: unknown): v is string {
  return typeof v === "string" && v.length > 0;
}

function isRawMarketplaceEvent(v: unknown): v is RawMarketplaceEvent {
  if (v === null || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return (
    typeof o.eventType === "string" &&
    typeof o.actor === "string" &&
    typeof o.ledgerSequence === "number" &&
    typeof o.data === "object" &&
    o.data !== null
  );
}

function parseActivityList(data: unknown): RawMarketplaceEvent[] {
  if (!Array.isArray(data)) return [];
  return data.filter(isRawMarketplaceEvent);
}

function addrString(x: unknown): string {
  if (typeof x === "string") return x;
  return "";
}

/**
 * The indexer serialises `price` as a string (BigInts have no JSON
 * representation — see `serialize()` in indexer/src/api/routes.ts), but
 * `Listing.price` is typed as `bigint` for on-chain arithmetic. Convert at
 * the fetch boundary so callers never see the raw wire value.
 */
function normalizeListing(raw: unknown): Listing {
  const l = raw as Listing & { price: unknown; amount?: unknown };
  const price =
    typeof l.price === "bigint" ? l.price : BigInt(l.price as string | number);
  // Indexer may serialise amount as a string; default to 1 (ERC-721).
  const amount = l.amount == null ? 1 : Number(l.amount);
  return { ...l, price, amount };
}

/** Parse an integer wire value (bigint, number or Decimal string) to bigint. */
function toBigIntValue(v: unknown): bigint {
  if (typeof v === "bigint") return v;
  if (typeof v === "number" && Number.isFinite(v)) return BigInt(Math.trunc(v));
  if (typeof v === "string" && v.length > 0) {
    // Prisma Decimal columns may serialise with a fractional part ("100.0000000").
    const intPart = v.split(".")[0];
    if (/^-?\d+$/.test(intPart)) return BigInt(intPart);
  }
  return BigInt(0);
}

/**
 * The indexer's `/auctions` routes return raw Prisma rows (camelCase:
 * `auctionId`, `highestBid`, `endTime`, ...) with BigInt/Decimal columns as
 * strings. Map both that shape and the snake_case contract shape onto
 * `Auction` so consumers can rely on `auction_id`, `highest_bid`, etc.
 */
export function normalizeAuction(raw: unknown): Auction {
  const a = (raw ?? {}) as Record<string, unknown>;
  const pick = (snake: string, camel: string) =>
    a[snake] !== undefined ? a[snake] : a[camel];
  const bidder = pick("highest_bidder", "highestBidder");
  return {
    auction_id: Number(pick("auction_id", "auctionId")),
    creator: addrString(a.creator),
    metadata_cid: (pick("metadata_cid", "metadataCid") as string | null) ?? undefined,
    collection: addrString(a.collection),
    token_id: Number(pick("token_id", "nftTokenId") ?? 0),
    amount: a.amount == null ? 1 : Number(a.amount),
    token: addrString(a.token),
    reserve_price: toBigIntValue(pick("reserve_price", "reservePrice")),
    highest_bid: toBigIntValue(pick("highest_bid", "highestBid")),
    highest_bidder: typeof bidder === "string" && bidder.length > 0 ? bidder : null,
    end_time: Number(pick("end_time", "endTime") ?? 0),
    status: String(a.status ?? "Active") as Auction["status"],
    recipients: Array.isArray(a.recipients) ? (a.recipients as Auction["recipients"]) : [],
    created_at: Number(pick("created_at", "createdAtLedger") ?? 0),
  };
}

function isRoyaltyStatsResponse(v: unknown): v is RoyaltyStatsResponse {
  if (v === null || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return (
    typeof o.totalEarned === "string" &&
    typeof o.payoutCount === "number" &&
    Number.isFinite(o.payoutCount) &&
    typeof o.lastPayout === "number" &&
    Number.isFinite(o.lastPayout)
  );
}

function isIndexerCollectionRow(v: unknown): v is IndexerCollectionRow {
  if (v === null || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return (
    typeof o.contractAddress === "string" &&
    typeof o.kind === "string" &&
    typeof o.creator === "string"
  );
}

function eventTypeToActivity(eventType: string): ActivityEvent["type"] {
  switch (eventType) {
    case "LISTING_CREATED":
      return "LISTED";
    case "ARTWORK_SOLD":
      return "PURCHASE";
    case "LISTING_CANCELLED":
      return "CANCELLED";
    default:
      return "SALE";
  }
}

/**
 * Fetches marketplace-related events for a wallet from the Afristore indexer.
 */
export async function getWalletActivity(
  publicKey: string,
): Promise<ActivityEvent[]> {
  if (!isNonEmptyString(publicKey)) return [];
  try {
    const raw = await fetchWithRetry<unknown>(
      `/wallets/${encodeURIComponent(publicKey)}/activity?limit=50`,
    );
    return parseActivityList(raw).map((ev) =>
      mapWalletEventToActivity(ev, publicKey),
    );
  } catch (e) {
    console.warn(
      "[indexer] getWalletActivity:",
      e instanceof Error ? e.message : e,
    );
    return [];
  }
}

function mapWalletEventToActivity(
  ev: RawMarketplaceEvent,
  publicKey: string,
): ActivityEvent {
  const data = ev.data;
  const listingIdRaw = ev.listingId;
  const listingIdNum = listingIdRaw != null ? Number(listingIdRaw) : 0;
  const ts = ev.ledgerTimestamp
    ? new Date(ev.ledgerTimestamp).getTime()
    : Date.now();
  const buyer = addrString(data.buyer);
  const artist = addrString(data.artist);
  const price = data.price != null ? String(data.price) : "0";

  let type = eventTypeToActivity(ev.eventType);
  let from = ev.actor;
  let to = ev.actor;

  if (ev.eventType === "LISTING_CREATED") {
    from = artist || ev.actor;
    to = config.contractId || "Contract";
  } else if (ev.eventType === "ARTWORK_SOLD") {
    if (buyer === publicKey) {
      type = "PURCHASE";
      from = artist;
      to = publicKey;
    } else {
      type = "SALE";
      from = artist;
      to = buyer;
    }
  } else if (ev.eventType === "LISTING_CANCELLED") {
    type = "CANCELLED";
    to = "—";
  }

  return {
    id: `ix_${ev.id}`,
    type,
    listing_id: Number.isFinite(listingIdNum) ? listingIdNum : 0,
    title: `Listing #${listingIdNum || "—"}`,
    price,
    timestamp: ts,
    from: from || "—",
    to: to || "—",
    tx_hash: `ledger_${ev.ledgerSequence}`,
  };
}

/**
 * Estimates total royalties for an artist from indexed sales (listing rows).
 */
export async function getRoyaltyStats(
  publicKey: string,
): Promise<RoyaltyStatsResponse> {
  const empty: RoyaltyStatsResponse = {
    totalEarned: "0",
    payoutCount: 0,
    lastPayout: 0,
  };
  if (!isNonEmptyString(publicKey)) return empty;
  try {
    const data = await fetchWithRetry<unknown>(
      `/wallets/${encodeURIComponent(publicKey)}/royalty-stats`,
    );
    if (isRoyaltyStatsResponse(data)) return data;
  } catch (e) {
    console.warn(
      "[indexer] getRoyaltyStats:",
      e instanceof Error ? e.message : e,
    );
  }
  return empty;
}

/**
 * Fetches activity (event timeline) for a specific marketplace listing.
 */
export async function getListingActivity(
  listingId: number,
): Promise<ActivityEvent[]> {
  if (!Number.isFinite(listingId)) return [];
  try {
    const raw = await fetchWithRetry<unknown>(`/listings/${listingId}/history`);
    return parseActivityList(raw).map((ev) =>
      mapListingHistoryEvent(ev, listingId),
    );
  } catch (e) {
    console.warn(
      "[indexer] getListingActivity:",
      e instanceof Error ? e.message : e,
    );
    return [];
  }
}

function mapListingHistoryEvent(
  ev: RawMarketplaceEvent,
  listingId: number,
): ActivityEvent {
  const data = ev.data;
  const ts = ev.ledgerTimestamp
    ? new Date(ev.ledgerTimestamp).getTime()
    : Date.now();
  const priceField = data.price ?? (data as { new_price?: unknown }).new_price;
  const price = priceField != null ? String(priceField) : "0";
  const artist = addrString(data.artist);
  const buyer = addrString(data.buyer);

  return {
    id: `lst_${ev.id}`,
    type: eventTypeToActivity(ev.eventType),
    listing_id: listingId,
    title: "Artwork",
    price,
    timestamp: ts,
    from: artist || ev.actor,
    to: buyer || config.contractId,
    tx_hash: `ledger_${ev.ledgerSequence}`,
  };
}

/**
 * Fetches bid history events for a specific auction.
 */
export async function getAuctionBids(
  auctionId: number,
): Promise<ActivityEvent[]> {
  if (!Number.isFinite(auctionId)) return [];
  try {
    const raw = await fetchWithRetry<unknown>(`/auctions/${auctionId}/bids`);
    return parseActivityList(raw).map((ev) =>
      mapAuctionBidEvent(ev, auctionId),
    );
  } catch (e) {
    console.warn(
      "[indexer] getAuctionBids:",
      e instanceof Error ? e.message : e,
    );
    return [];
  }
}

function mapAuctionBidEvent(
  ev: RawMarketplaceEvent,
  auctionId: number,
): ActivityEvent {
  const data = ev.data;
  const ts = ev.ledgerTimestamp
    ? new Date(ev.ledgerTimestamp).getTime()
    : Date.now();
  const amountField =
    data.bid_amount ??
    (data as { amount?: unknown }).amount ??
    (data as { price?: unknown }).price;
  const price = amountField != null ? String(amountField) : "0";
  const bidder = addrString(data.bidder);

  return {
    id: `bid_${ev.id}`,
    type: "SALE",
    listing_id: auctionId,
    title: `Auction #${auctionId}`,
    price,
    timestamp: ts,
    from: bidder || ev.actor,
    to: config.contractId,
    tx_hash: `ledger_${ev.ledgerSequence}`,
  };
}

/**
 * Deployed collections from the indexer (Supplementary to on-chain `all_collections` when the indexer is synced).
 */
export async function getCollections(
  filter: CollectionFilter = {},
): Promise<{ collections: IndexerCollectionRow[]; total: number }> {
  const pageSize = filter.limit ?? INDEXER_PAGE_SIZE;
  try {
    // With `page`, return that one page. Without it, page through every row so
    // callers such as the sitemap still see the full list.
    const collections: IndexerCollectionRow[] = [];
    let total = 0;
    for (let offset = filter.page != null ? (filter.page - 1) * pageSize : 0; ; offset += pageSize) {
      const params = new URLSearchParams();
      if (filter.kind) params.set("kind", filter.kind);
      if (filter.creator) params.set("creator", filter.creator);
      params.set("limit", String(pageSize));
      params.set("offset", String(offset));
      const raw = await fetchWithRetry<unknown>(`/collections?${params.toString()}`);
      const pageItems = unwrapItems(raw).filter(isIndexerCollectionRow);
      collections.push(...pageItems);
      total = unwrapTotal(raw, collections.length);
      if (filter.page != null || pageItems.length < pageSize || offset + pageSize >= INDEXER_MAX_OFFSET) break;
    }
    return { collections, total: filter.page != null ? total : collections.length };
  } catch (e) {
    console.warn(
      "[indexer] getCollections:",
      e instanceof Error ? e.message : e,
    );
    return { collections: [], total: 0 };
  }
}

/**
 * Fetch a single collection by contract address from the indexer.
 */
export async function getCollection(address: string): Promise<IndexerCollectionRow | null> {
  if (!isNonEmptyString(address)) return null;
  try {
    const raw = await fetchWithRetry<unknown>(`/collections/${encodeURIComponent(address)}`);
    if (isIndexerCollectionRow(raw)) return raw;
    return null;
  } catch (e) {
    console.warn(
      "[indexer] getCollection:",
      e instanceof Error ? e.message : e,
    );
    return null;
  }
}

/**
 * Fetch royalty stats for an artist (alias for getRoyaltyStats for server-side usage)
 */
export async function fetchRoyaltyStats(
  publicKey: string,
): Promise<RoyaltyStatsResponse> {
  return getRoyaltyStats(publicKey);
}

/**
 * Fetch artist listings from the indexer
 */
export async function fetchArtistListings(
  publicKey: string
): Promise<Listing[]> {
  if (!isNonEmptyString(publicKey)) return [];
  try {
    const data = await fetchWithRetry<unknown>(
      `/listings?artist=${encodeURIComponent(publicKey)}`,
    );
    if (Array.isArray(data)) return data.map(normalizeListing);
    if (
      data &&
      typeof data === "object" &&
      Array.isArray((data as { listings?: unknown }).listings)
    ) {
      return (data as { listings: unknown[] }).listings.map(normalizeListing);
    }
    return [];
  } catch (e) {
    console.warn(
      "[indexer] fetchArtistListings:",
      e instanceof Error ? e.message : e,
    );
    return [];
  }
}

export interface WalletPreferences {
  walletAddress?: string;
  theme?: string;
  currency?: string;
  language?: string;
  priceAlerts?: boolean;
  offerUpdates?: boolean;
  auctionEndings?: boolean;
}

/**
 * Load per-wallet preferences from the indexer.
 */
export async function getWalletPreferences(
  publicKey: string,
): Promise<WalletPreferences> {
  if (!isNonEmptyString(publicKey)) return {};
  try {
    const data = await fetchWithRetry<unknown>(
      `/wallets/${encodeURIComponent(publicKey)}/preferences`,
    );
    if (data && typeof data === "object" && !Array.isArray(data)) {
      return data as WalletPreferences;
    }
    return {};
  } catch (e) {
    console.warn(
      "[indexer] getWalletPreferences:",
      e instanceof Error ? e.message : e,
    );
    return {};
  }
}

/**
 * Persist per-wallet preferences to the indexer.
 * Sends a SEP-10-style signed challenge proving control of `publicKey`.
 */
export async function putWalletPreferences(
  publicKey: string,
  prefs: Pick<WalletPreferences, "theme" | "currency" | "language" | "priceAlerts" | "offerUpdates" | "auctionEndings">,
): Promise<WalletPreferences> {
  if (!isNonEmptyString(publicKey)) return {};
  const url = indexerApiUrl(`/wallets/${encodeURIComponent(publicKey)}/preferences`);
  try {
    const auth = await signWalletChallenge(publicKey);
    // Only forward fields the indexer schema accepts (strict validation).
    const body: Record<string, unknown> = {};
    if (prefs.theme !== undefined) body.theme = prefs.theme;
    if (prefs.currency !== undefined) body.currency = prefs.currency;
    if (prefs.language !== undefined) body.language = prefs.language;
    if (prefs.priceAlerts !== undefined) body.priceAlerts = prefs.priceAlerts;
    const res = await axios.put<WalletPreferences>(url, body, {
      timeout: DEFAULT_TIMEOUT_MS,
      validateStatus: (s) => s < 400,
      headers: {
        "x-wallet-challenge": encodeURIComponent(auth.challenge),
        "x-wallet-signature": auth.signature,
      },
    });
    return res.data;
  } catch (e) {
    console.warn(
      "[indexer] putWalletPreferences:",
      e instanceof Error ? e.message : e,
    );
    throw e;
  }
}

export interface MarketplaceStats {
  totalListings: number;
  activeListings: number;
  totalSales: number;
  activeUsers?: number;
  totalVolume?: string;
}

/**
 * Fetch marketplace-wide aggregates from the indexer.
 */
export async function fetchMarketplaceStats(): Promise<MarketplaceStats | null> {
  try {
    const raw = await fetchWithRetry<unknown>("/stats");
    if (
      raw &&
      typeof raw === "object" &&
      !Array.isArray(raw) &&
      typeof (raw as { totalListings?: unknown }).totalListings === "number"
    ) {
      const o = raw as Record<string, unknown>;
      return {
        totalListings: Number(o.totalListings ?? 0),
        activeListings: Number(o.activeListings ?? 0),
        totalSales: Number(o.totalSales ?? 0),
        ...(typeof o.activeUsers === "number" && Number.isFinite(o.activeUsers)
          ? { activeUsers: o.activeUsers }
          : {}),
        ...(typeof o.totalVolume === "string"
          ? { totalVolume: o.totalVolume }
          : {}),
      };
    }
    return null;
  } catch (e) {
    console.warn(
      "[indexer] fetchMarketplaceStats:",
      e instanceof Error ? e.message : e,
    );
    return null;
  }
}

// ─────────────────────────────────────────────────────────────
// SSE (Server-Sent Events) for real-time wallet notifications
// ─────────────────────────────────────────────────────────────

export interface WalletEvent {
  id: string;
  type: "PRICE_ALERT" | "OFFER_RECEIVED" | "OFFER_ACCEPTED" | "OFFER_REJECTED" | "AUCTION_ENDING" | "AUCTION_WON" | "AUCTION_OUTBID" | "SALE" | "PURCHASE" | "ROYALTY";
  title: string;
  message: string;
  timestamp: number;
  read: boolean;
  link?: string;
  data?: Record<string, unknown>;
}

export type SSEEventType = WalletEvent["type"];

/**
 * Creates an EventSource connection to the wallet-specific SSE stream.
 * @param walletAddress - The connected wallet's public key
 * @param onEvent - Callback fired when a new event is received
 * @param onError - Callback fired when the connection encounters an error
 * @returns Object with close function to terminate the connection
 */
export function createWalletSSEConnection(
  walletAddress: string,
  onEvent: (event: WalletEvent) => void,
  onError?: (error: Event) => void,
): { close: () => void } {
  if (!isNonEmptyString(walletAddress)) {
    return { close: () => {} };
  }

  const url = indexerApiUrl(`/wallets/${encodeURIComponent(walletAddress)}/events`);

  let eventSource: EventSource | null = null;
  let reconnectAttempts = 0;
  const maxReconnectAttempts = 5;
  const reconnectDelayMs = 3000;
  let reconnectTimeout: ReturnType<typeof setTimeout> | null = null;

  const connect = () => {
    try {
      eventSource = new EventSource(url);

      eventSource.onopen = () => {
        reconnectAttempts = 0;
        console.info("[SSE] Connected to wallet event stream:", walletAddress.slice(0, 8) + "...");
      };

      eventSource.onmessage = (messageEvent) => {
        try {
          const rawData = JSON.parse(messageEvent.data);
          const event: WalletEvent = {
            id: rawData.id || `evt_${Date.now()}_${Math.random().toString(36).slice(2)}`,
            type: rawData.type || "SALE",
            title: rawData.title || "Notification",
            message: rawData.message || "",
            timestamp: rawData.timestamp || Date.now(),
            read: false,
            link: rawData.link,
            data: rawData.data,
          };
          onEvent(event);
        } catch (parseError) {
          console.warn("[SSE] Failed to parse event:", parseError);
        }
      };

      eventSource.onerror = (error) => {
        console.warn("[SSE] Connection error:", error);
        onError?.(error);

        // Attempt reconnection with exponential backoff
        if (eventSource) {
          eventSource.close();
          eventSource = null;
        }

        if (reconnectAttempts < maxReconnectAttempts) {
          const delay = reconnectDelayMs * Math.pow(2, reconnectAttempts);
          console.info(`[SSE] Reconnecting in ${delay}ms (attempt ${reconnectAttempts + 1}/${maxReconnectAttempts})`);
          reconnectTimeout = setTimeout(() => {
            reconnectAttempts++;
            connect();
          }, delay);
        } else {
          console.error("[SSE] Max reconnection attempts reached");
        }
      };
    } catch (err) {
      console.error("[SSE] Failed to create EventSource:", err);
      onError?.(new Event("error"));
    }
  };

  connect();

  return {
    close: () => {
      if (reconnectTimeout) {
        clearTimeout(reconnectTimeout);
        reconnectTimeout = null;
      }
      if (eventSource) {
        eventSource.close();
        eventSource = null;
        console.info("[SSE] Disconnected from wallet event stream");
      }
    },
  };
}

/**
 * Fetch listings from the indexer with optional filters and pagination.
 * Throws if the indexer is unreachable so callers can fall back to on-chain.
 */
export async function fetchListings(options: {
  status?: string;
  owner?: string;
  artist?: string;
  category?: string;
  sort?: string;
  limit?: number;
  offset?: number;
  minPrice?: string;
  maxPrice?: string;
  search?: string;
} = {}): Promise<{ listings: Listing[]; total?: number }> {
  const params = new URLSearchParams();
  if (options.status) params.set("status", options.status);
  if (options.owner) params.set("owner", options.owner);
  if (options.artist) params.set("artist", options.artist);
  if (options.category) params.set("category", options.category);
  if (options.sort) params.set("sort", options.sort);
  if (options.limit != null) params.set("limit", String(options.limit));
  if (options.offset != null) params.set("offset", String(options.offset));
  if (options.minPrice) params.set("minPrice", options.minPrice);
  if (options.maxPrice) params.set("maxPrice", options.maxPrice);
  if (options.search) params.set("search", options.search);
  const q = params.toString();
  const raw = await fetchWithRetry<unknown>(`/listings${q ? `?${q}` : ""}`);
  if (raw == null) return { listings: [] };
  // If paginated, indexer returns { listings, total }
  if (
    typeof raw === "object" &&
    !Array.isArray(raw) &&
    (raw as Record<string, unknown>).listings
  ) {
    const r = raw as { listings: unknown; total?: number };
    return {
      listings: Array.isArray(r.listings)
        ? r.listings.map(normalizeListing)
        : [],
      total: r.total,
    };
  }
  if (Array.isArray(raw)) return { listings: raw.map(normalizeListing) };
  return { listings: [] };
}

/**
 * Fetch auctions from the indexer with optional filters.
 * Throws if the indexer is unreachable so callers can fall back to on-chain.
 */
export async function fetchAuctions(
  options: {
    creator?: string;
    status?: string;
  } = {},
): Promise<Auction[]> {
  // The indexer caps each page; page through so callers get every auction.
  const auctions: Auction[] = [];
  for (let offset = 0; ; offset += INDEXER_PAGE_SIZE) {
    const params = new URLSearchParams();
    if (options.creator) params.set("creator", options.creator);
    if (options.status) params.set("status", options.status);
    params.set("limit", String(INDEXER_PAGE_SIZE));
    params.set("offset", String(offset));
    const raw = await fetchWithRetry<unknown>(`/auctions?${params.toString()}`);
    const isList =
      Array.isArray(raw) ||
      (raw != null && typeof raw === "object" && Array.isArray((raw as { items?: unknown }).items));
    if (!isList) throw new Error("Invalid response from auction indexer");
    const pageItems = unwrapItems(raw);
    auctions.push(...pageItems.map(normalizeAuction));
    if (pageItems.length < INDEXER_PAGE_SIZE || offset + INDEXER_PAGE_SIZE >= INDEXER_MAX_OFFSET) break;
  }
  return auctions;
}

/**
 * Fetch every listing currently owned by `owner`, regardless of status.
 *
 * A purchased listing flips to `Sold` with `owner` set to the buyer, so it
 * never appears in the `status=Active` feed. Querying by owner (with no status
 * filter) is the only way to see a wallet's collection.
 */
export async function fetchOwnedListings(owner: string): Promise<Listing[]> {
  if (!isNonEmptyString(owner)) return [];
  // Unlike fetchListings, let failures propagate so the UI can show an error
  // instead of an (indistinguishable) empty collection.
  const raw = await fetchWithRetry<unknown>(
    `/listings?owner=${encodeURIComponent(owner)}&limit=1000`,
  );
  if (Array.isArray(raw)) return raw.map(normalizeListing);
  if (
    raw &&
    typeof raw === "object" &&
    Array.isArray((raw as { listings?: unknown }).listings)
  ) {
    return (raw as { listings: unknown[] }).listings.map(normalizeListing);
  }
  return [];
}

export interface IndexedOffer extends Offer {
  listing?: Listing | null;
}

export function normalizeOffer(raw: unknown): IndexedOffer {
  const o = (raw ?? {}) as Record<string, unknown>;
  const pick = (snake: string, camel: string) =>
    o[snake] !== undefined ? o[snake] : o[camel];
  const rawListing = o.listing;
  return {
    offer_id: Number(pick("offer_id", "offerId")),
    listing_id: Number(pick("listing_id", "listingId")),
    offerer: addrString(o.offerer),
    amount: toBigIntValue(o.amount),
    token: addrString(o.token),
    status: String(o.status ?? "Pending") as Offer["status"],
    created_at: Number(pick("created_at", "createdAtLedger") ?? 0),
    listing:
      rawListing && typeof rawListing === "object"
        ? normalizeListing(rawListing)
        : null,
  };
}

/**
 * Fetch offers from the indexer with optional filters (`offerer`, `owner`,
 * `listing_id`, `status`, `limit`, `offset`), including listing summaries.
 * Throws if the indexer is unreachable so callers can fall back to on-chain.
 */
export async function fetchOffers(
  options: {
    listing_id?: number;
    offerer?: string;
    owner?: string;
    status?: string;
    limit?: number;
    offset?: number;
  } = {},
): Promise<{ offers: IndexedOffer[]; total?: number }> {
  const params = new URLSearchParams();
  if (options.listing_id != null)
    params.set("listing_id", String(options.listing_id));
  if (options.offerer) params.set("offerer", options.offerer);
  if (options.owner) params.set("owner", options.owner);
  if (options.status) params.set("status", options.status);
  if (options.limit != null) params.set("limit", String(options.limit));
  if (options.offset != null) params.set("offset", String(options.offset));
  const q = params.toString();
  const raw = await fetchWithRetry<unknown>(`/offers${q ? `?${q}` : ""}`);
  if (raw == null) return { offers: [], total: 0 };
  const isList =
    Array.isArray(raw) ||
    (raw != null &&
      typeof raw === "object" &&
      (Array.isArray((raw as { items?: unknown }).items) ||
        Array.isArray((raw as { offers?: unknown }).offers)));
  if (!isList) throw new Error("Invalid response from offer indexer");
  const pageItems = unwrapItems(raw);
  return {
    offers: pageItems.map(normalizeOffer),
    total: unwrapTotal(raw, pageItems.length),
  };
}

export interface StakedNftRow {
  tokenAddress: string;
  tokenId: string;
  stakedAt: string;
  rewardsEarned?: string;
}

/**
 * Fetch all active staked NFTs for a wallet, paging through `/wallets/:address/staked`.
 */
export async function fetchWalletStakedNfts(
  address: string,
): Promise<StakedNftRow[]> {
  if (!isNonEmptyString(address)) return [];
  const rows: StakedNftRow[] = [];
  for (let offset = 0; ; offset += INDEXER_PAGE_SIZE) {
    const params = new URLSearchParams({
      limit: String(INDEXER_PAGE_SIZE),
      offset: String(offset),
    });
    const raw = await fetchWithRetry<unknown>(
      `/wallets/${encodeURIComponent(address)}/staked?${params.toString()}`,
    );
    const pageItems = unwrapItems(raw) as StakedNftRow[];
    rows.push(...pageItems);
    if (
      pageItems.length < INDEXER_PAGE_SIZE ||
      offset + INDEXER_PAGE_SIZE >= INDEXER_MAX_OFFSET
    ) {
      break;
    }
  }
  return rows;
}

/**
 * Fetch a single listing (with optional metadata) from the indexer.
 */
export async function fetchListingById(id: number): Promise<Listing | null> {
  if (!Number.isFinite(id)) return null;
  try {
    const raw = await fetchWithRetry<unknown>(`/listings/${id}`);
    return raw ? normalizeListing(raw) : null;
  } catch (e) {
    console.warn(
      "[indexer] fetchListingById:",
      e instanceof Error ? e.message : e,
    );
    return null;
  }
}

export interface OwnedToken {
  collectionAddress: string;
  tokenId: number;
  name?: string;
  image?: string;
}

function normalizeOwnedToken(raw: unknown): OwnedToken | null {
  if (!raw || typeof raw !== "object") return null;
  const token = raw as Record<string, unknown>;
  const metadata =
    token.metadata && typeof token.metadata === "object"
      ? (token.metadata as Record<string, unknown>)
      : {};
  const collectionAddress =
    token.collectionAddress ?? token.tokenAddress ?? token.collection;
  const tokenId = Number(token.tokenId ?? token.token_id ?? token.nftTokenId);
  if (
    typeof collectionAddress !== "string" ||
    !collectionAddress ||
    !Number.isSafeInteger(tokenId) ||
    tokenId < 0
  ) {
    return null;
  }
  const name = token.name ?? token.title ?? metadata.title;
  const image = token.image ?? metadata.image;
  const imageUrl =
    typeof image === "string" && image.trim()
      ? cidToGatewayUrl(image)
      : undefined;
  return {
    collectionAddress,
    tokenId,
    ...(typeof name === "string" ? { name } : {}),
    ...(imageUrl ? { image: imageUrl } : {}),
  };
}

/**
 * Fetch tokens owned by a specific wallet.
 */
export async function getOwnedTokens(publicKey: string): Promise<OwnedToken[]> {
  if (!isNonEmptyString(publicKey)) return [];
  try {
    const raw = await fetchWithRetry<unknown>(
      `/wallets/${encodeURIComponent(publicKey)}/tokens`,
    );
    if (Array.isArray(raw)) return raw as OwnedToken[];
    if (raw && typeof raw === "object") {
      const response = raw as Record<string, unknown>;
      const rows = [
        ...(Array.isArray(response.ownedListings) ? response.ownedListings : []),
        ...(Array.isArray(response.stakedNFTs) ? response.stakedNFTs : []),
      ];
      const tokens = rows
        .map(normalizeOwnedToken)
        .filter((token): token is OwnedToken => token !== null);
      const deduplicated = new Map<string, OwnedToken>();
      for (const token of tokens) {
        const key = `${token.collectionAddress}-${token.tokenId}`;
        const existing = deduplicated.get(key);
        deduplicated.set(key, {
          ...existing,
          ...token,
          name: token.name || existing?.name,
          image: token.image || existing?.image,
        });
      }
      return [...deduplicated.values()];
    }
    return [];
  } catch (e) {
    console.warn(
      "[indexer] getOwnedTokens:",
      e instanceof Error ? e.message : e,
    );

    // Remove mock data and throw the error to be handled by the caller
    throw e;
  }
}
