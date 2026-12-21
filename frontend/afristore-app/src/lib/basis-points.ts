// ─────────────────────────────────────────────────────────────
// lib/basis-points.ts — parsing basis-point (BPS) inputs
// ─────────────────────────────────────────────────────────────

/** 10 000 basis points = 100%. */
export const MAX_BPS = 10_000;

const WHOLE_NUMBER = /^\d+$/;

/**
 * Parses a basis-point value typed by a user, such as a platform fee.
 *
 * Contracts store BPS as `u32`, so only a plain whole number from 0 to `max`
 * is accepted. `parseInt` would silently turn "5.5" into 5 and "500abc" into
 * 500; this returns `null` for those instead, and for signs, exponents and
 * blank input.
 */
export function parseWholeBps(raw: string, max: number = MAX_BPS): number | null {
  const value = raw.trim();
  if (!WHOLE_NUMBER.test(value)) return null;
  const bps = Number(value);
  return bps <= max ? bps : null;
}
