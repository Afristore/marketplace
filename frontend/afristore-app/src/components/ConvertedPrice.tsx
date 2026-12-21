"use client";

// ─────────────────────────────────────────────────────────────
// components/ConvertedPrice.tsx — "≈ €12.40" under a token amount
// ─────────────────────────────────────────────────────────────

import { useDisplayPrice } from "@/hooks/useDisplayPrice";
import { resolvePriceToken } from "@/lib/displayPrice";

interface ConvertedPriceProps {
  /** Amount in the token's base units. */
  amount: bigint;
  /** Contract address of the token the price is in. */
  tokenAddress?: string;
  /** Token symbol, used when the address is not a configured token. */
  symbol?: string;
  className?: string;
}

/**
 * The price in the user's display currency, for showing next to the amount in
 * its own token. Renders nothing when the display currency is that token or no
 * rate is available, so it never repeats or invents a value.
 */
export function ConvertedPrice({ amount, tokenAddress, symbol, className }: ConvertedPriceProps) {
  const price = useDisplayPrice(amount, resolvePriceToken(tokenAddress, symbol));
  if (!price.converted) return null;
  return (
    <p className={className} data-testid="converted-price">
      {price.text}
    </p>
  );
}
