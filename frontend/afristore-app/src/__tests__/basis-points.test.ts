/**
 * Whole-number basis-point parsing for the launchpad platform fee (#1510).
 */
import { MAX_BPS, parseWholeBps } from "@/lib/basis-points";

describe("parseWholeBps", () => {
  it.each([
    ["0", 0],
    ["1", 1],
    ["500", 500],
    ["10000", 10_000],
    ["  250 ", 250],
    ["0500", 500],
  ])("accepts %p as %p", (raw, bps) => {
    expect(parseWholeBps(raw)).toBe(bps);
  });

  it.each([
    // parseInt would have accepted each of these.
    ["5.5", "decimal"],
    ["500.0", "decimal"],
    ["500abc", "trailing characters"],
    ["1e3", "exponent"],
    ["+500", "sign"],
    ["-1", "negative"],
    ["0x10", "hex"],
    ["5 00", "inner space"],
    ["", "blank"],
    ["   ", "blank"],
    ["10001", "above 100%"],
    ["99999999999999999999", "far above 100%"],
  ])("rejects %p (%s)", (raw) => {
    expect(parseWholeBps(raw)).toBeNull();
  });

  it("uses 10 000 bps (100%) as the default maximum and honours a lower one", () => {
    expect(MAX_BPS).toBe(10_000);
    expect(parseWholeBps("2000", 1000)).toBeNull();
    expect(parseWholeBps("1000", 1000)).toBe(1000);
  });
});
