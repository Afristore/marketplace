import { stroopsToXlm } from "@/lib/contract";

/** Units of each currency per 1 USD. XLM is converted with `xlmUsd` instead. */
export interface DisplayRates {
  /** USD per 1 XLM. */
  xlmUsd: number;
  /** Optional: EUR per 1 USD. */
  eurPerUsd?: number;
  /** Optional: NGN per 1 USD. */
  ngnPerUsd?: number;
}

const STROOPS_PER_XLM = 10_000_000;

function group(value: string): string {
  const [whole, fraction] = value.split(".");
  const grouped = Intl.NumberFormat("en-US").format(BigInt(whole));
  return fraction ? `${grouped}.${fraction}` : grouped;
}

/**
 * Formats a price in stroops for the user's display currency (#1353).
 *
 * XLM, and any currency that has no usable rate, are shown in XLM so a price is
 * never shown in the wrong unit or as NaN.
 */
export function formatDisplayPrice(stroops: bigint, currency: string, rates?: DisplayRates): string {
  const xlm = `${group(stroopsToXlm(stroops))} XLM`;
  const xlmUsd = rates?.xlmUsd;
  if (!xlmUsd || !Number.isFinite(xlmUsd) || xlmUsd <= 0) return xlm;

  const usd = (Number(stroops) / STROOPS_PER_XLM) * xlmUsd;
  const money = (amount: number, code: string) =>
    new Intl.NumberFormat("en-US", { style: "currency", currency: code }).format(amount);

  switch (currency) {
    case "USDC":
    case "USD":
      return `${money(usd, "USD")} USDC`;
    case "EUR":
      return rates?.eurPerUsd && rates.eurPerUsd > 0 ? money(usd * rates.eurPerUsd, "EUR") : xlm;
    case "NGN":
      return rates?.ngnPerUsd && rates.ngnPerUsd > 0 ? money(usd * rates.ngnPerUsd, "NGN") : xlm;
    default:
      return xlm;
  }
}
