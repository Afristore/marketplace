"use client";

import { useEffect, useState } from "react";
import { useOptionalSettings } from "@/context/SettingsContext";
import {
  getDisplayPrice,
  type DisplayPrice,
  type DisplayRates,
  type PriceToken,
} from "@/lib/displayPrice";
import { fetchDisplayRates } from "@/lib/displayRates";

export { resolvePriceToken } from "@/lib/displayPrice";

/** The user's display currency from Settings ("XLM" outside the provider). */
export function useDisplayCurrency(): string {
  return useOptionalSettings()?.settings.currency ?? "XLM";
}

/**
 * Exchange rates, loaded only when `needed` (i.e. some price on screen is not
 * already in the display currency). Undefined until they arrive.
 */
export function useDisplayRates(needed: boolean): DisplayRates | undefined {
  const [rates, setRates] = useState<DisplayRates | undefined>();

  useEffect(() => {
    if (!needed) return;
    let cancelled = false;
    void fetchDisplayRates().then((loaded) => {
      if (!cancelled) setRates(loaded);
    });
    return () => {
      cancelled = true;
    };
  }, [needed]);

  return rates;
}

/**
 * Formats a price for the user's display currency. Returns the original token
 * amount until rates load, or when the price cannot be converted.
 */
export function useDisplayPrice(amount: bigint, token: PriceToken): DisplayPrice {
  const currency = useDisplayCurrency();
  const rates = useDisplayRates(currency !== token.symbol);
  return getDisplayPrice(amount, token, currency, rates);
}
