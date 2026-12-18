import { describe, expect, it } from "vitest";
import { formatDisplayPrice } from "@/lib/displayPrice";

const TEN_XLM = 100_000_000n;

describe("formatDisplayPrice (#1353)", () => {
  it("keeps XLM as the default", () => {
    expect(formatDisplayPrice(TEN_XLM, "XLM", { xlmUsd: 0.12 })).toBe("10 XLM");
  });

  it("converts to USDC with the XLM/USD rate", () => {
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: 0.12 })).toBe("$1.20 USDC");
  });

  it("converts to EUR and NGN only when a rate is known", () => {
    const rates = { xlmUsd: 0.12, eurPerUsd: 0.9, ngnPerUsd: 1500 };
    expect(formatDisplayPrice(TEN_XLM, "EUR", rates)).toBe("€1.08");
    expect(formatDisplayPrice(TEN_XLM, "NGN", rates)).toBe("NGN 1,800.00");
    expect(formatDisplayPrice(TEN_XLM, "EUR", { xlmUsd: 0.12 })).toBe("10 XLM");
  });

  it("falls back to XLM when the rate is missing or invalid", () => {
    expect(formatDisplayPrice(TEN_XLM, "USDC")).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: 0 })).toBe("10 XLM");
    expect(formatDisplayPrice(TEN_XLM, "USDC", { xlmUsd: Number.NaN })).toBe("10 XLM");
  });
});
