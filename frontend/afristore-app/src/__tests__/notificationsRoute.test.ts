/**
 * @jest-environment node
 */
import { GET } from "@/app/api/notifications/route";

const EXPECTED_INDEXER_URL = (
  process.env.NEXT_PUBLIC_INDEXER_URL ?? "http://localhost:4000"
).replace(/\/$/, "");

function makeRequest(url: string) {
  return new Request(url, { method: "GET" });
}

describe("GET /api/notifications", () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  it("fetches wallet activity from the indexer /api prefix for a standard address", async () => {
    const address = "GPUBKEY123456";
    const mockEvents = [
      {
        id: "evt_1",
        eventType: "OFFER_CREATED",
        ledgerTimestamp: "2026-01-01T00:00:00.000Z",
        actor: "GBUYER",
        data: { artist: address },
      },
    ];
    const fetchSpy = jest.spyOn(global, "fetch").mockResolvedValue(
      new Response(JSON.stringify(mockEvents), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    const res = await GET(
      makeRequest(`http://localhost/api/notifications?address=${address}`),
    );

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledWith(
      `${EXPECTED_INDEXER_URL}/api/wallets/${address}/activity?limit=20`,
    );
    expect(res.status).toBe(200);
    const body = await res.json();
    expect(body.unread_count).toBe(1);
    expect(body.notifications).toHaveLength(1);
    expect(body.notifications[0]).toMatchObject({
      id: "evt_1",
      type: "OFFER_RECEIVED",
      title: "New Offer Received",
      read: false,
      link: "/offers/incoming",
    });
  });

  it("URL-encodes addresses containing special URL characters", async () => {
    const rawAddress = "GABC/123?foo=bar#baz";
    const fetchSpy = jest.spyOn(global, "fetch").mockResolvedValue(
      new Response(JSON.stringify([]), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    const res = await GET(
      makeRequest(
        `http://localhost/api/notifications?address=${encodeURIComponent(rawAddress)}`,
      ),
    );

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledWith(
      `${EXPECTED_INDEXER_URL}/api/wallets/${encodeURIComponent(rawAddress)}/activity?limit=20`,
    );
    expect(res.status).toBe(200);
    await expect(res.json()).resolves.toEqual({
      notifications: [],
      unread_count: 0,
    });
  });

  it("returns a 400 JSON error when the address parameter is missing", async () => {
    const fetchSpy = jest.spyOn(global, "fetch");

    const res = await GET(makeRequest("http://localhost/api/notifications"));

    expect(fetchSpy).not.toHaveBeenCalled();
    expect(res.status).toBe(400);
    await expect(res.json()).resolves.toEqual({
      error: "Missing address parameter",
    });
  });
});
