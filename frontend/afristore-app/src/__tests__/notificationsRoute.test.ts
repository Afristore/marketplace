/**
 * @jest-environment node
 */
import { GET } from "@/app/api/notifications/route";

describe("GET /api/notifications", () => {
  const originalFetch = global.fetch;

  afterEach(() => {
    global.fetch = originalFetch;
  });

  it("reads wallet activity from the indexer's /api route (#1492)", async () => {
    const fetchMock = jest.fn().mockResolvedValue(
      new Response(JSON.stringify([]), { status: 200 }),
    );
    global.fetch = fetchMock as unknown as typeof fetch;

    const res = await GET(new Request("http://localhost/api/notifications?address=GWALLET"));

    expect(res.status).toBe(200);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toMatch(
      /\/api\/wallets\/GWALLET\/activity\?limit=20$/,
    );
  });
});
