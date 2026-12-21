/**
 * @jest-environment node
 */

function makeRequest(url: string) {
  return new Request(url, { method: "GET" });
}

describe("GET /api/notifications", () => {
  const originalFetch = global.fetch;
  const originalIndexerUrl = process.env.NEXT_PUBLIC_INDEXER_URL;
  let mockFetch: jest.Mock;

  beforeEach(() => {
    jest.resetModules();
    delete process.env.NEXT_PUBLIC_INDEXER_URL;
    mockFetch = jest.fn();
    global.fetch = mockFetch as unknown as typeof fetch;
  });

  afterEach(() => {
    global.fetch = originalFetch;
    if (originalIndexerUrl === undefined) {
      delete process.env.NEXT_PUBLIC_INDEXER_URL;
    } else {
      process.env.NEXT_PUBLIC_INDEXER_URL = originalIndexerUrl;
    }
    jest.restoreAllMocks();
  });

  async function loadGet() {
    const mod = await import("@/app/api/notifications/route");
    return mod.GET;
  }

  it("reads wallet activity from the indexer's /api route (#1492)", async () => {
    mockFetch.mockResolvedValueOnce(
      new Response(JSON.stringify([]), { status: 200 }),
    );

    const GET = await loadGet();
    const res = await GET(
      makeRequest("http://localhost/api/notifications?address=GWALLET"),
    );

    expect(res.status).toBe(200);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(String(mockFetch.mock.calls[0][0])).toMatch(
      /\/api\/wallets\/GWALLET\/activity\?limit=20$/,
    );
  });

  it("returns 400 and skips fetch when address is missing", async () => {
    const GET = await loadGet();
    const res = await GET(makeRequest("http://localhost/api/notifications"));

    expect(res.status).toBe(400);
    await expect(res.json()).resolves.toEqual({
      error: "Missing address parameter",
    });
    expect(mockFetch).not.toHaveBeenCalled();
  });

  it("returns 400 and skips fetch when address is empty", async () => {
    const GET = await loadGet();
    const res = await GET(
      makeRequest("http://localhost/api/notifications?address="),
    );

    expect(res.status).toBe(400);
    await expect(res.json()).resolves.toEqual({
      error: "Missing address parameter",
    });
    expect(mockFetch).not.toHaveBeenCalled();
  });

  it("fetches indexer activity with /api prefix and maps notifications", async () => {
    const address = "G" + "A".repeat(55);
    const ledgerTimestamp = "2026-01-15T12:00:00.000Z";
    const expectedTimestamp = new Date(ledgerTimestamp).getTime();

    mockFetch.mockResolvedValueOnce(
      new Response(
        JSON.stringify([
          {
            id: "evt-1",
            eventType: "OFFER_CREATED",
            ledgerTimestamp,
            actor: "GBUYER",
            data: { artist: address },
          },
          {
            id: "evt-2",
            eventType: "ARTWORK_SOLD",
            ledgerTimestamp,
            actor: address,
            data: { artist: "GOTHER" },
          },
          {
            id: "evt-3",
            eventType: "AUCTION_FINALIZED",
            ledgerTimestamp,
            actor: "GSYSTEM",
            data: { winner: address },
          },
          {
            id: "evt-4",
            eventType: "LISTING_CREATED",
            ledgerTimestamp,
            listingId: "42",
            actor: address,
            data: {},
          },
        ]),
        { status: 200, headers: { "Content-Type": "application/json" } },
      ),
    );

    const GET = await loadGet();
    const res = await GET(
      makeRequest(`http://localhost/api/notifications?address=${address}`),
    );

    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(mockFetch).toHaveBeenCalledWith(
      `http://localhost:4000/api/wallets/${address}/activity?limit=20`,
    );
    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      unread_count: 4,
      notifications: [
        {
          id: "evt-1",
          type: "OFFER_RECEIVED",
          title: "New Offer Received",
          message: "You received a new offer on your NFT",
          timestamp: expectedTimestamp,
          read: false,
          link: "/offers/incoming",
        },
        {
          id: "evt-2",
          type: "PURCHASE",
          title: "Artwork Purchased!",
          message: "You successfully purchased the NFT",
          timestamp: expectedTimestamp,
          read: false,
          link: "/profile",
        },
        {
          id: "evt-3",
          type: "AUCTION_WON",
          title: "Auction Won!",
          message: "You successfully won the auction",
          timestamp: expectedTimestamp,
          read: false,
          link: "/profile",
        },
        {
          id: "evt-4",
          type: "SALE",
          title: "Listing Created",
          message: "Your NFT has been listed for sale",
          timestamp: expectedTimestamp,
          read: false,
          link: "/listings/42",
        },
      ],
    });
  });

  it("URL-encodes special characters in address to prevent path/query injection", async () => {
    const rawAddress = "GABC/../../admin?foo=bar#frag +1";
    const expectedEncoded = encodeURIComponent(rawAddress);

    mockFetch.mockResolvedValueOnce(
      new Response(JSON.stringify([]), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    const GET = await loadGet();
    const res = await GET(
      makeRequest(
        `http://localhost/api/notifications?address=${expectedEncoded}`,
      ),
    );

    expect(mockFetch).toHaveBeenCalledWith(
      `http://localhost:4000/api/wallets/${expectedEncoded}/activity?limit=20`,
    );
    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      notifications: [],
      unread_count: 0,
    });
  });

  it("strips trailing slash from NEXT_PUBLIC_INDEXER_URL before appending /api", async () => {
    process.env.NEXT_PUBLIC_INDEXER_URL = "https://indexer.example.com/";
    mockFetch.mockResolvedValueOnce(
      new Response(JSON.stringify([]), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    const GET = await loadGet();
    const res = await GET(
      makeRequest("http://localhost/api/notifications?address=GPUBKEY"),
    );

    expect(mockFetch).toHaveBeenCalledWith(
      "https://indexer.example.com/api/wallets/GPUBKEY/activity?limit=20",
    );
    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      notifications: [],
      unread_count: 0,
    });
  });

  it("returns empty notifications when the indexer responds with a non-OK status", async () => {
    mockFetch.mockResolvedValueOnce(
      new Response(JSON.stringify({ error: "Not found" }), { status: 404 }),
    );

    const GET = await loadGet();
    const res = await GET(
      makeRequest("http://localhost/api/notifications?address=GPUBKEY"),
    );

    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      notifications: [],
      unread_count: 0,
    });
  });

  it("returns empty notifications and logs when fetch throws", async () => {
    const errorSpy = jest.spyOn(console, "error").mockImplementation(() => {});
    mockFetch.mockRejectedValueOnce(new Error("network failure"));

    const GET = await loadGet();
    const res = await GET(
      makeRequest("http://localhost/api/notifications?address=GPUBKEY"),
    );

    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      notifications: [],
      unread_count: 0,
    });
    expect(errorSpy).toHaveBeenCalledWith(
      "Failed to fetch historical notifications in API route:",
      expect.any(Error),
    );
  });
});
