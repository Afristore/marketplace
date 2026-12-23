/**
 * #1492 — the indexer mounts every HTTP route under `/api`
 * (`app.use("/api", routes)` in `indexer/src/index.ts`), so each request the
 * frontend sends to it must carry that prefix.
 */
import fs from "fs";
import path from "path";
import axios from "axios";
import { INDEXER_API_PREFIX, indexerApiUrl } from "@/lib/indexer-url";
import {
  createWalletSSEConnection,
  fetchArtistListings,
  fetchAuctions,
  fetchListingById,
  fetchListings,
  fetchMarketplaceStats,
  fetchOffers,
  fetchOwnedListings,
  getCollection,
  getCollections,
  getAuctionBids,
  getListingActivity,
  getOwnedTokens,
  getRoyaltyStats,
  getWalletActivity,
  getWalletPreferences,
  putWalletPreferences,
} from "@/lib/indexer";

const INDEXER = "https://indexer.example";
const WALLET = "GABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRSTUVW";
const COLLECTION = "CABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRSTUVW";

jest.mock("@/lib/config", () => ({
  config: {
    ...jest.requireActual("@/lib/config").config,
    indexerUrl: "https://indexer.example",
  },
}));
jest.mock("axios");
jest.mock("@/lib/freighter", () => ({
  signWalletChallenge: jest.fn().mockResolvedValue({
    challenge: "afristore preferences\nTimestamp: 1234567890123",
    signature: "signed-challenge",
  }),
}));

const mockedAxios = axios as jest.Mocked<typeof axios>;

describe("indexerApiUrl", () => {
  it("joins the indexer origin, the /api prefix and the route path", () => {
    expect(INDEXER_API_PREFIX).toBe("/api");
    expect(indexerApiUrl("/listings?limit=10")).toBe(`${INDEXER}/api/listings?limit=10`);
    expect(indexerApiUrl(`/wallets/${WALLET}/events`)).toBe(
      `${INDEXER}/api/wallets/${WALLET}/events`,
    );
  });

  it("rejects a path without a leading slash instead of building a broken URL", () => {
    expect(() => indexerApiUrl("listings")).toThrow(/must start with "\/"/);
  });
});

describe("lib/indexer.ts GET requests (fetchWithRetry)", () => {
  beforeEach(() => {
    mockedAxios.get.mockReset();
    mockedAxios.get.mockResolvedValue({ data: [], status: 200 });
  });

  const cases: Array<[string, () => Promise<unknown>, string]> = [
    ["getWalletActivity", () => getWalletActivity(WALLET), `/wallets/${WALLET}/activity?limit=50`],
    ["getRoyaltyStats", () => getRoyaltyStats(WALLET), `/wallets/${WALLET}/royalty-stats`],
    ["getListingActivity", () => getListingActivity(7), "/listings/7/history"],
    ["getAuctionBids", () => getAuctionBids(7), "/auctions/7/bids"],
    ["getCollections", () => getCollections(), "/collections?"],
    ["getCollection", () => getCollection(COLLECTION), `/collections/${COLLECTION}`],
    ["fetchArtistListings", () => fetchArtistListings(WALLET), `/listings?artist=${WALLET}`],
    ["getWalletPreferences", () => getWalletPreferences(WALLET), `/wallets/${WALLET}/preferences`],
    ["fetchMarketplaceStats", () => fetchMarketplaceStats(), "/stats"],
    ["fetchListings", () => fetchListings({ limit: 5 }), "/listings?limit=5"],
    ["fetchAuctions", () => fetchAuctions(), "/auctions?"],
    ["fetchOwnedListings", () => fetchOwnedListings(WALLET), `/listings?owner=${WALLET}&limit=1000`],
    ["fetchOffers", () => fetchOffers({ status: "Pending" }), "/offers?status=Pending"],
    ["fetchListingById", () => fetchListingById(3), "/listings/3"],
    ["getOwnedTokens", () => getOwnedTokens(WALLET), `/wallets/${WALLET}/tokens`],
  ];

  it.each(cases)("%s requests %s under /api", async (_name, call, route) => {
    await call().catch(() => undefined);
    expect(mockedAxios.get).toHaveBeenCalledTimes(1);
    const url = mockedAxios.get.mock.calls[0][0];
    expect(url.startsWith(`${INDEXER}/api${route}`)).toBe(true);
  });
});

describe("putWalletPreferences", () => {
  it("PUTs to /api/wallets/:address/preferences", async () => {
    mockedAxios.put.mockResolvedValue({ data: { theme: "dark" }, status: 200 });
    await putWalletPreferences(WALLET, { theme: "dark" });
    expect(mockedAxios.put).toHaveBeenCalledTimes(1);
    expect(mockedAxios.put.mock.calls[0][0]).toBe(`${INDEXER}/api/wallets/${WALLET}/preferences`);
  });
});

describe("createWalletSSEConnection", () => {
  const originalEventSource = (globalThis as { EventSource?: unknown }).EventSource;
  const opened: string[] = [];

  beforeAll(() => {
    class FakeEventSource {
      onopen: (() => void) | null = null;
      onmessage: ((e: MessageEvent) => void) | null = null;
      onerror: ((e: Event) => void) | null = null;
      constructor(url: string) {
        opened.push(url);
      }
      close() {}
    }
    (globalThis as { EventSource?: unknown }).EventSource = FakeEventSource;
  });

  afterAll(() => {
    (globalThis as { EventSource?: unknown }).EventSource = originalEventSource;
  });

  it("subscribes to /api/wallets/:address/events", () => {
    const conn = createWalletSSEConnection(WALLET, () => undefined);
    conn.close();
    expect(opened).toEqual([`${INDEXER}/api/wallets/${WALLET}/events`]);
  });
});

describe("no indexer request bypasses indexerApiUrl", () => {
  const SRC = path.resolve(__dirname, "..");

  function sourceFiles(dir: string): string[] {
    return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) return entry.name === "__tests__" ? [] : sourceFiles(full);
      return /\.(ts|tsx)$/.test(entry.name) ? [full] : [];
    });
  }

  it("builds no URL from config.indexerUrl outside lib/indexer-url.ts", () => {
    const offenders = sourceFiles(SRC)
      .filter((file) => !file.endsWith(path.join("lib", "indexer-url.ts")))
      .filter((file) => fs.readFileSync(file, "utf8").includes("${config.indexerUrl}"))
      .map((file) => path.relative(SRC, file));
    expect(offenders).toEqual([]);
  });
});
