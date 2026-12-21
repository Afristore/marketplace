// ─────────────────────────────────────────────────────────────
// lib/displayRates.ts — exchange rates for the display currency
// ─────────────────────────────────────────────────────────────
//
// One CoinGecko request gives every rate the display currencies need:
// XLM and USDC priced in USD, EUR and NGN. EUR and NGN per USD are taken from
// USDC (a USD stablecoin), falling back to XLM's own quotes.
//
// When the request fails, the XLM/USD rate falls back to the existing chain in
// lib/xlmRate.ts (env var, then default). EUR and NGN have no fallback: prices
// stay in their own token rather than being converted with a made-up rate.

import { getStaticXlmUsdRate } from "./xlmRate";
import type { DisplayRates } from "./displayPrice";

const COINGECKO_RATES_URL =
  "https://api.coingecko.com/api/v3/simple/price?ids=stellar,usd-coin&vs_currencies=usd,eur,ngn";

const CACHE_TTL_MS = 5 * 60 * 1000;

let cached: { rates: DisplayRates; expiresAt: number } | null = null;
let inFlight: Promise<DisplayRates> | null = null;

type Quote = { usd?: unknown; eur?: unknown; ngn?: unknown };

function positive(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : undefined;
}

/** Fiat per USD, from a quote that has both the fiat and USD prices. */
function perUsd(quote: Quote | undefined, fiat: "eur" | "ngn"): number | undefined {
  const usd = positive(quote?.usd);
  const value = positive(quote?.[fiat]);
  return usd && value ? value / usd : undefined;
}

/** Turns a CoinGecko `simple/price` response into display rates. */
export function parseDisplayRates(data: unknown): DisplayRates {
  const body = (data ?? {}) as { stellar?: Quote; "usd-coin"?: Quote };
  const stellar = body.stellar;
  const usdc = body["usd-coin"];
  return {
    xlmUsd: positive(stellar?.usd) ?? getStaticXlmUsdRate(),
    eurPerUsd: perUsd(usdc, "eur") ?? perUsd(stellar, "eur"),
    ngnPerUsd: perUsd(usdc, "ngn") ?? perUsd(stellar, "ngn"),
  };
}

async function loadDisplayRates(): Promise<DisplayRates> {
  try {
    const res = await fetch(COINGECKO_RATES_URL);
    if (res.ok) {
      const rates = parseDisplayRates(await res.json());
      cached = { rates, expiresAt: Date.now() + CACHE_TTL_MS };
      return rates;
    }
  } catch {
    // Network or CORS failure: fall through to the XLM-only fallback.
  }
  return { xlmUsd: getStaticXlmUsdRate() };
}

/**
 * Display rates, cached for five minutes and shared by every caller, so a page
 * full of prices makes one request. Never rejects.
 */
export function fetchDisplayRates(): Promise<DisplayRates> {
  if (cached && Date.now() < cached.expiresAt) return Promise.resolve(cached.rates);
  if (!inFlight) {
    inFlight = loadDisplayRates().finally(() => {
      inFlight = null;
    });
  }
  return inFlight;
}

/** Clears the cache. For tests. */
export function __resetDisplayRatesCache(): void {
  cached = null;
  inFlight = null;
}
