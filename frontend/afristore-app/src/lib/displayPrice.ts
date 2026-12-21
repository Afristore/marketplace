// ─────────────────────────────────────────────────────────────
// lib/displayPrice.ts — prices in the user's display currency
// ─────────────────────────────────────────────────────────────
//
// Prices are stored in the token a listing or offer is made in (XLM, USDC,
// AFRI, …). The display currency setting (XLM, USDC, EUR or NGN) only changes
// how a price is *shown*; payments are always made in the original token.
// A price is converted only when every rate it needs is known. Otherwise it is
// shown in its own token, so a value is never shown in the wrong unit, as NaN,
// or with an invented rate.

import { formatTokenAmount, getTokenConfigByAddress } from "@/config/tokens";

/** The currencies a user can pick in Settings. */
export const DISPLAY_CURRENCIES = ["XLM", "USDC", "EUR", "NGN"] as const;
export type DisplayCurrency = (typeof DISPLAY_CURRENCIES)[number];

/** Exchange rates used for display. All optional rates may be missing. */
export interface DisplayRates {
  /** USD per 1 XLM. */
  xlmUsd: number;
  /** EUR per 1 USD. */
  eurPerUsd?: number;
  /** NGN per 1 USD. */
  ngnPerUsd?: number;
}

/** What is needed to read a token amount: its symbol and decimals. */
export interface PriceToken {
  symbol: string;
  decimals: number;
}

/** The token XLM listings are priced in (stroops, 7 decimals). */
export const XLM_TOKEN: PriceToken = { symbol: "XLM", decimals: 7 };

/**
 * The token a price is in: the configured token at `tokenAddress` when known,
 * otherwise `symbol` (e.g. a listing's `currency`) with Stellar's 7 decimals.
 */
export function resolvePriceToken(tokenAddress?: string, symbol?: string): PriceToken {
  const known = tokenAddress ? getTokenConfigByAddress(tokenAddress) : undefined;
  if (known) return { symbol: known.symbol, decimals: known.decimals };
  return { symbol: symbol || "XLM", decimals: 7 };
}

export interface DisplayPrice {
  /** What to show: converted (prefixed with "≈") or the original amount. */
  text: string;
  /** The amount in the token it is priced and paid in, e.g. "10 XLM". */
  original: string;
  /** True when `text` is a conversion into the display currency. */
  converted: boolean;
}

function isRate(value: number | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

/** Groups the whole part of a decimal string: "1234567.5" → "1,234,567.5". */
function groupDigits(value: string): string {
  const negative = value.startsWith("-");
  const [whole, fraction] = (negative ? value.slice(1) : value).split(".");
  const grouped = Intl.NumberFormat("en-US").format(BigInt(whole));
  return `${negative ? "-" : ""}${grouped}${fraction ? `.${fraction}` : ""}`;
}

/** The exact token amount with its symbol, e.g. "1,250.5 USDC". */
export function formatTokenPrice(amount: bigint, token: PriceToken): string {
  return `${groupDigits(formatTokenAmount(amount, token.decimals))} ${token.symbol}`;
}

/**
 * USD value of one whole unit of `symbol`, when it can be known: XLM from the
 * live XLM/USD rate, USDC at its 1:1 USD peg. Any other token has no rate.
 */
export function usdPerToken(symbol: string, rates?: DisplayRates): number | null {
  if (symbol === "XLM") return isRate(rates?.xlmUsd) ? rates!.xlmUsd : null;
  if (symbol === "USDC") return 1;
  return null;
}

function toWholeUnits(amount: bigint, decimals: number): number {
  return Number(formatTokenAmount(amount, decimals));
}

function formatNumber(value: number, maxFractionDigits: number): string {
  return new Intl.NumberFormat("en-US", {
    minimumFractionDigits: 0,
    maximumFractionDigits: maxFractionDigits,
  }).format(value);
}

function formatFiat(value: number, code: "EUR" | "NGN"): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: code,
    currencyDisplay: "narrowSymbol",
  }).format(value);
}

/**
 * Shows `amount` (in `token`'s base units) in the display `currency`.
 *
 * Returns the original amount unchanged when the currency is the token itself,
 * when the currency is unknown, or when a rate it needs is missing.
 */
export function getDisplayPrice(
  amount: bigint,
  token: PriceToken,
  currency: string,
  rates?: DisplayRates,
): DisplayPrice {
  const original = formatTokenPrice(amount, token);
  const unconverted: DisplayPrice = { text: original, original, converted: false };
  if (currency === token.symbol) return unconverted;

  const usdPer = usdPerToken(token.symbol, rates);
  if (usdPer === null) return unconverted;
  const usd = toWholeUnits(amount, token.decimals) * usdPer;

  let text: string | null = null;
  switch (currency) {
    case "XLM":
      if (isRate(rates?.xlmUsd)) text = `${formatNumber(usd / rates!.xlmUsd, 2)} XLM`;
      break;
    case "USDC":
      text = `${formatNumber(usd, 2)} USDC`;
      break;
    case "EUR":
      if (isRate(rates?.eurPerUsd)) text = formatFiat(usd * rates!.eurPerUsd, "EUR");
      break;
    case "NGN":
      if (isRate(rates?.ngnPerUsd)) text = formatFiat(usd * rates!.ngnPerUsd, "NGN");
      break;
  }

  return text === null ? unconverted : { text: `≈ ${text}`, original, converted: true };
}

/** Shorthand for an XLM price in stroops. */
export function formatDisplayPrice(stroops: bigint, currency: string, rates?: DisplayRates): string {
  return getDisplayPrice(stroops, XLM_TOKEN, currency, rates).text;
}
