/**
 * Exchange rates for the display currency (#1416).
 */
import {
  __resetDisplayRatesCache,
  fetchDisplayRates,
  parseDisplayRates,
} from "@/lib/displayRates";
import { DEFAULT_XLM_USD_RATE } from "@/lib/xlmRate";

const QUOTES = {
  stellar: { usd: 0.25, eur: 0.23, ngn: 400 },
  "usd-coin": { usd: 1.0, eur: 0.92, ngn: 1550 },
};

const mockFetch = jest.fn();
const originalFetch = global.fetch;

beforeEach(() => {
  __resetDisplayRatesCache();
  mockFetch.mockReset();
  global.fetch = mockFetch as unknown as typeof fetch;
  delete process.env.NEXT_PUBLIC_XLM_USD_RATE;
});

afterAll(() => {
  global.fetch = originalFetch;
});

describe("parseDisplayRates", () => {
  it("takes XLM/USD from XLM and EUR/NGN per USD from USDC", () => {
    expect(parseDisplayRates(QUOTES)).toEqual({ xlmUsd: 0.25, eurPerUsd: 0.92, ngnPerUsd: 1550 });
  });

  it("derives EUR/NGN per USD from XLM's quotes when USDC is missing", () => {
    const rates = parseDisplayRates({ stellar: QUOTES.stellar });
    expect(rates.xlmUsd).toBe(0.25);
    expect(rates.eurPerUsd).toBeCloseTo(0.92);
    expect(rates.ngnPerUsd).toBeCloseTo(1600);
  });

  it("leaves out rates it cannot trust instead of guessing", () => {
    expect(
      parseDisplayRates({ stellar: { usd: 0, eur: "x" }, "usd-coin": { usd: 1, eur: -1 } }),
    ).toEqual({ xlmUsd: DEFAULT_XLM_USD_RATE, eurPerUsd: undefined, ngnPerUsd: undefined });
    expect(parseDisplayRates(null)).toEqual({
      xlmUsd: DEFAULT_XLM_USD_RATE,
      eurPerUsd: undefined,
      ngnPerUsd: undefined,
    });
  });
});

describe("fetchDisplayRates", () => {
  it("requests every rate in one CoinGecko call", async () => {
    mockFetch.mockResolvedValue({ ok: true, json: async () => QUOTES });

    await expect(fetchDisplayRates()).resolves.toEqual({
      xlmUsd: 0.25,
      eurPerUsd: 0.92,
      ngnPerUsd: 1550,
    });
    const url = new URL(String(mockFetch.mock.calls[0][0]));
    expect(url.hostname).toBe("api.coingecko.com");
    expect(url.searchParams.get("ids")).toBe("stellar,usd-coin");
    expect(url.searchParams.get("vs_currencies")).toBe("usd,eur,ngn");
  });

  it("shares one request between concurrent callers and caches the result", async () => {
    mockFetch.mockResolvedValue({ ok: true, json: async () => QUOTES });

    const [a, b] = await Promise.all([fetchDisplayRates(), fetchDisplayRates()]);
    const c = await fetchDisplayRates();

    expect(a).toEqual(b);
    expect(c).toEqual(a);
    expect(mockFetch).toHaveBeenCalledTimes(1);
  });

  it("falls back to the configured XLM/USD rate, with no fiat rates, when the request fails", async () => {
    process.env.NEXT_PUBLIC_XLM_USD_RATE = "0.2";
    mockFetch.mockRejectedValue(new Error("offline"));

    await expect(fetchDisplayRates()).resolves.toEqual({ xlmUsd: 0.2 });
  });

  it("does not cache a failed request", async () => {
    mockFetch
      .mockResolvedValueOnce({ ok: false, json: async () => ({}) })
      .mockResolvedValueOnce({ ok: true, json: async () => QUOTES });

    await expect(fetchDisplayRates()).resolves.toEqual({ xlmUsd: DEFAULT_XLM_USD_RATE });
    await expect(fetchDisplayRates()).resolves.toEqual({
      xlmUsd: 0.25,
      eurPerUsd: 0.92,
      ngnPerUsd: 1550,
    });
  });
});
