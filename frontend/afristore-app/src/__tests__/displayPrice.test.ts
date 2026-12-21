/**
 * Display-currency formatting (#1353, #1416). Prices are converted only when
 * every rate needed is known; otherwise the token amount is shown unchanged.
 */
import { SUPPORTED_TOKENS } from "@/config/tokens";
import {
  DISPLAY_CURRENCIES,
  formatDisplayPrice,
  formatTokenPrice,
  getDisplayPrice,
  resolvePriceToken,
  usdPerToken,
  XLM_TOKEN,
} from "@/lib/displayPrice";

const TEN_XLM = 100_000_000n;
const USDC = { symbol: "USDC", decimals: 7 };
const AFRI = { symbol: "AFRI", decimals: 7 };
const RATES = { xlmUsd: 0.12, eurPerUsd: 0.9, ngnPerUsd: 1500 };

describe("formatDisplayPrice (#1353)", () => {
  it("keeps XLM as the default", () => {
    expect(formatDisplayPrice(TEN_XLM, "XLM", RATES)).toBe("10 XLM");
  });

  it("converts to USDC with the XLM/USD rate", () => {
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: 0.12 })).toBe("≈ 1.2 USDC");
  });

  it("converts to EUR and NGN only when a rate is known", () => {
    expect(formatDisplayPrice(TEN_XLM, "EUR", RATES)).toBe("≈ €1.08");
    expect(formatDisplayPrice(TEN_XLM, "NGN", RATES)).toBe("≈ ₦1,800.00");
    expect(formatDisplayPrice(TEN_XLM, "EUR", { xlmUsd: 0.12 })).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "NGN", { xlmUsd: 0.12 })).toBe("10 XLM");
  });

  it("falls back to XLM when the rate is missing or invalid", () => {
    expect(formatDisplayPrice(TEN_XLM, "USDC")).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: 0 })).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: Number.NaN })).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "EUR", { xlmUsd: 0.12, eurPerUsd: -1 })).toBe("10 XLM");
  });

  it("offers exactly the currencies in Settings", () => {
    expect(DISPLAY_CURRENCIES).toEqual(["XLM", "USDC", "EUR", "NGN"]);
  });
});

describe("getDisplayPrice (#1416)", () => {
  it("returns the original amount and marks conversions", () => {
    expect(getDisplayPrice(TEN_XLM, XLM_TOKEN, "XLM", RATES)).toEqual({
      text: "10 XLM",
      original: "10 XLM",
      converted: false,
    });
    expect(getDisplayPrice(TEN_XLM, XLM_TOKEN, "EUR", RATES)).toEqual({
      text: "≈ €1.08",
      original: "10 XLM",
      converted: true,
    });
  });

  it("converts USDC-priced listings using the USD peg, not as if they were XLM", () => {
    const twelveUsdc = 120_000_000n;
    expect(getDisplayPrice(twelveUsdc, USDC, "XLM", RATES).text).toBe("≈ 100 XLM");
    expect(getDisplayPrice(twelveUsdc, USDC, "EUR", RATES).text).toBe("≈ €10.80");
    expect(getDisplayPrice(twelveUsdc, USDC, "NGN", RATES).text).toBe("≈ ₦18,000.00");
    expect(getDisplayPrice(twelveUsdc, USDC, "USDC", RATES).text).toBe("12 USDC");
  });

  it("never converts a token with no known rate", () => {
    for (const currency of DISPLAY_CURRENCIES) {
      expect(getDisplayPrice(TEN_XLM, AFRI, currency, RATES)).toEqual({
        text: "10 AFRI",
        original: "10 AFRI",
        converted: false,
      });
    }
  });

  it("shows an unknown display currency as the original amount", () => {
    expect(getDisplayPrice(TEN_XLM, XLM_TOKEN, "JPY", RATES).converted).toBe(false);
  });

  it("groups digits and keeps exact token decimals in the original amount", () => {
    expect(formatTokenPrice(12_345_678_912_345n, XLM_TOKEN)).toBe("1,234,567.8912345 XLM");
    expect(getDisplayPrice(12_345_678_912_345n, XLM_TOKEN, "USDC", RATES).text).toBe(
      "≈ 148,148.15 USDC",
    );
  });

  it("knows USD rates only for XLM (live) and USDC (peg)", () => {
    expect(usdPerToken("XLM", RATES)).toBe(0.12);
    expect(usdPerToken("XLM")).toBeNull();
    expect(usdPerToken("USDC")).toBe(1);
    expect(usdPerToken("AFRI", RATES)).toBeNull();
  });
});

describe("resolvePriceToken", () => {
  it("uses the configured token for a known address", () => {
    const token = SUPPORTED_TOKENS[0];
    expect(resolvePriceToken(token.address, "IGNORED")).toEqual({
      symbol: token.symbol,
      decimals: token.decimals,
    });
  });

  it("falls back to the given symbol, then XLM, with 7 decimals", () => {
    expect(resolvePriceToken("CUNKNOWN", "USDC")).toEqual({ symbol: "USDC", decimals: 7 });
    expect(resolvePriceToken(undefined, undefined)).toEqual(XLM_TOKEN);
  });
});
