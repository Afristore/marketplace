// ─────────────────────────────────────────────────────────────
// lib/splitter-shares.ts — royalty splitter beneficiary shares
// ─────────────────────────────────────────────────────────────
//
// The royalty splitter contract stores each beneficiary's share in basis
// points (1 BPS = 0.01%). `initialize` rejects the split unless every share is
// above zero, the shares total exactly 10 000, no address repeats and there
// are at most 20 beneficiaries. The form collects percentages, so this module
// converts them to BPS exactly (no floating point) and applies the same rules
// before anything is sent on-chain.

import { MAX_BPS } from "./basis-points";

/** Shares must add up to exactly this many basis points (100%). */
export const SPLITTER_TOTAL_BPS = MAX_BPS;

/** `MAX_BENEFICIARIES` in contracts/royalty-splitter/src/storage.rs. */
export const SPLITTER_MAX_BENEFICIARIES = 20;

/** A beneficiary and their share of each payout, in basis points. */
export interface SplitterRecipient {
  address: string;
  shareBps: number;
}

/** One row of the splitter form, as typed. */
export interface BeneficiaryInput {
  address: string;
  percentage: string;
}

export type BeneficiaryValidation =
  | { ok: true; recipients: SplitterRecipient[] }
  | { ok: false; error: string };

// Up to two decimal places: 0.01% is one basis point, the contract's unit.
const PERCENTAGE = /^(\d{1,3})(?:\.(\d{1,2}))?$/;

/**
 * Converts a percentage typed by the user to basis points, exactly:
 * "33.33" → 3333, "12.5" → 1250, "100" → 10000. Returns `null` when the input
 * is not a plain number with at most two decimal places.
 */
export function percentageToBps(input: string): number | null {
  const match = PERCENTAGE.exec(input.trim());
  if (!match) return null;
  const [, whole, fraction = ""] = match;
  return Number(whole) * 100 + Number(fraction.padEnd(2, "0"));
}

/** Formats basis points as a percentage without rounding: 3333 → "33.33". */
export function formatBpsAsPercentage(bps: number): string {
  const whole = Math.trunc(bps / 100);
  const fraction = Math.abs(bps % 100);
  if (fraction === 0) return String(whole);
  return `${whole}.${String(fraction).padStart(2, "0").replace(/0$/, "")}`;
}

function shortAddress(address: string): string {
  return address.length > 12 ? `${address.slice(0, 4)}…${address.slice(-4)}` : address;
}

/**
 * Validates the splitter form and, when it is valid, returns the exact
 * recipients to deploy. Rows where both fields are blank are ignored.
 */
export function validateBeneficiaries(rows: BeneficiaryInput[]): BeneficiaryValidation {
  const filled = rows.filter(
    (row) => row.address.trim() !== "" || row.percentage.trim() !== "",
  );
  if (filled.length === 0) {
    return { ok: false, error: "Add at least one beneficiary." };
  }
  if (filled.length > SPLITTER_MAX_BENEFICIARIES) {
    return {
      ok: false,
      error: `A splitter can have at most ${SPLITTER_MAX_BENEFICIARIES} beneficiaries.`,
    };
  }

  const recipients: SplitterRecipient[] = [];
  for (const row of filled) {
    const address = row.address.trim();
    if (!address) {
      return { ok: false, error: "All beneficiaries must have an address." };
    }
    const shareBps = percentageToBps(row.percentage);
    if (shareBps === null || shareBps <= 0 || shareBps > SPLITTER_TOTAL_BPS) {
      return {
        ok: false,
        error:
          "Each percentage must be more than 0 and at most 100, with up to two decimal places (e.g. 33.33).",
      };
    }
    recipients.push({ address, shareBps });
  }

  const seen = new Set<string>();
  for (const { address } of recipients) {
    // Stellar addresses are upper-case base32; compare case-insensitively so
    // a lower-cased copy of the same address is still caught.
    const key = address.toUpperCase();
    if (seen.has(key)) {
      return {
        ok: false,
        error: `Each beneficiary address can only be added once: ${shortAddress(address)} appears more than once.`,
      };
    }
    seen.add(key);
  }

  const totalBps = recipients.reduce((sum, r) => sum + r.shareBps, 0);
  if (totalBps !== SPLITTER_TOTAL_BPS) {
    return {
      ok: false,
      error: `Total percentages must equal exactly 100% (currently ${formatBpsAsPercentage(totalBps)}%).`,
    };
  }

  return { ok: true, recipients };
}

/**
 * Last check before deploying: the same rules the contract's `initialize`
 * enforces. Throws instead of letting a deploy succeed and `initialize` revert,
 * which would leave an unusable, uninitialised splitter on-chain.
 */
export function assertValidSplit(recipients: SplitterRecipient[]): void {
  if (recipients.length === 0 || recipients.length > SPLITTER_MAX_BENEFICIARIES) {
    throw new Error(
      `A splitter needs between 1 and ${SPLITTER_MAX_BENEFICIARIES} beneficiaries.`,
    );
  }
  for (const { shareBps } of recipients) {
    if (!Number.isInteger(shareBps) || shareBps <= 0) {
      throw new Error("Every beneficiary share must be a positive whole number of basis points.");
    }
  }
  const addresses = recipients.map((r) => r.address.toUpperCase());
  if (new Set(addresses).size !== addresses.length) {
    throw new Error("Each beneficiary address can only be added once.");
  }
  const totalBps = recipients.reduce((sum, r) => sum + r.shareBps, 0);
  if (totalBps !== SPLITTER_TOTAL_BPS) {
    throw new Error(
      `Beneficiary shares must total ${SPLITTER_TOTAL_BPS} basis points (got ${totalBps}).`,
    );
  }
}
