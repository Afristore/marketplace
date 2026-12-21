/**
 * Royalty splitter share validation (#1508, #1509).
 * The contract takes shares in basis points that must total exactly 10 000.
 */
import {
  assertValidSplit,
  formatBpsAsPercentage,
  percentageToBps,
  SPLITTER_MAX_BENEFICIARIES,
  validateBeneficiaries,
} from "@/lib/splitter-shares";

const A = "GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNA";
const B = "GBBZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNB";
const C = "GCCZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNC";

const row = (address: string, percentage: string) => ({ address, percentage });

describe("percentageToBps", () => {
  it.each([
    ["100", 10_000],
    ["50", 5_000],
    ["33.33", 3_333],
    ["33.34", 3_334],
    ["12.5", 1_250],
    ["0.01", 1],
    ["0", 0],
    [" 25 ", 2_500],
    ["007", 700],
  ])("converts %p to %p basis points exactly", (input, bps) => {
    expect(percentageToBps(input)).toBe(bps);
  });

  it.each(["", "abc", "33.333", "-5", "1e2", "50%", ".5", "5.", "1000", "1,5"])(
    "rejects %p",
    (input) => {
      expect(percentageToBps(input)).toBeNull();
    },
  );
});

describe("formatBpsAsPercentage", () => {
  it.each([
    [10_000, "100"],
    [9_999, "99.99"],
    [3_333, "33.33"],
    [1_250, "12.5"],
    [1, "0.01"],
    [0, "0"],
  ])("formats %p bps as %p%%", (bps, text) => {
    expect(formatBpsAsPercentage(bps)).toBe(text);
  });
});

describe("validateBeneficiaries", () => {
  it("accepts a decimal split totalling 100% and keeps every basis point (#1508)", () => {
    const result = validateBeneficiaries([
      row(A, "33.33"),
      row(B, "33.33"),
      row(C, "33.34"),
    ]);

    // parseInt used to submit 33 + 33 + 33 = 99%, which the contract rejects.
    expect(result).toEqual({
      ok: true,
      recipients: [
        { address: A, shareBps: 3_333 },
        { address: B, shareBps: 3_333 },
        { address: C, shareBps: 3_334 },
      ],
    });
  });

  it("trims addresses and ignores fully blank rows", () => {
    expect(validateBeneficiaries([row(` ${A} `, "60"), row("", ""), row(B, "40")])).toEqual({
      ok: true,
      recipients: [
        { address: A, shareBps: 6_000 },
        { address: B, shareBps: 4_000 },
      ],
    });
  });

  it("requires at least one beneficiary", () => {
    expect(validateBeneficiaries([row("", "")])).toEqual({
      ok: false,
      error: "Add at least one beneficiary.",
    });
  });

  it("requires an address on every filled row", () => {
    expect(validateBeneficiaries([row(A, "50"), row("", "50")])).toEqual({
      ok: false,
      error: "All beneficiaries must have an address.",
    });
  });

  it.each(["0", "0.00", "100.01", "33.333", "abc", ""])(
    "rejects the percentage %p, which the contract would refuse or the form would round",
    (percentage) => {
      const result = validateBeneficiaries([row(A, percentage), row(B, "100")]);
      expect(result.ok).toBe(false);
      expect(!result.ok && result.error).toMatch(/more than 0 and at most 100, with up to two decimal places/);
    },
  );

  it("reports the exact total when it is not 100%", () => {
    expect(validateBeneficiaries([row(A, "33.33"), row(B, "33.33"), row(C, "33.33")])).toEqual({
      ok: false,
      error: "Total percentages must equal exactly 100% (currently 99.99%).",
    });
    expect(validateBeneficiaries([row(A, "70"), row(B, "40")])).toEqual({
      ok: false,
      error: "Total percentages must equal exactly 100% (currently 110%).",
    });
  });

  describe("duplicate addresses (#1509)", () => {
    it("rejects the same address on two rows", () => {
      expect(validateBeneficiaries([row(A, "50"), row(A, "50")])).toEqual({
        ok: false,
        error: "Each beneficiary address can only be added once: GAAZ…CWNA appears more than once.",
      });
    });

    it("compares trimmed addresses", () => {
      const result = validateBeneficiaries([row(A, "50"), row(`  ${A}\t`, "50")]);
      expect(result.ok).toBe(false);
      expect(!result.ok && result.error).toMatch(/only be added once/);
    });

    it("ignores letter case", () => {
      const result = validateBeneficiaries([row(A, "50"), row(A.toLowerCase(), "50")]);
      expect(result.ok).toBe(false);
      expect(!result.ok && result.error).toMatch(/only be added once/);
    });

    it("flags duplicates even when the total is also wrong", () => {
      const result = validateBeneficiaries([row(A, "10"), row(B, "10"), row(A, "10")]);
      expect(!result.ok && result.error).toMatch(/only be added once/);
    });
  });

  it(`allows at most ${SPLITTER_MAX_BENEFICIARIES} beneficiaries, like the contract`, () => {
    const rows = Array.from({ length: SPLITTER_MAX_BENEFICIARIES + 1 }, (_, i) =>
      row(`G${String(i).padStart(55, "A")}`, "1"),
    );
    expect(validateBeneficiaries(rows)).toEqual({
      ok: false,
      error: "A splitter can have at most 20 beneficiaries.",
    });
  });
});

describe("assertValidSplit", () => {
  it("accepts shares totalling 10 000 bps", () => {
    expect(() =>
      assertValidSplit([
        { address: A, shareBps: 3_333 },
        { address: B, shareBps: 6_667 },
      ]),
    ).not.toThrow();
  });

  it.each([
    [[], /between 1 and 20/],
    [[{ address: A, shareBps: 9_900 }], /total 10000 basis points \(got 9900\)/],
    [[{ address: A, shareBps: 0 }, { address: B, shareBps: 10_000 }], /positive whole number/],
    [[{ address: A, shareBps: 33.5 }, { address: B, shareBps: 9_966.5 }], /positive whole number/],
    [[{ address: A, shareBps: 5_000 }, { address: A, shareBps: 5_000 }], /only be added once/],
  ])("rejects an invalid split %#", (recipients, message) => {
    expect(() => assertValidSplit(recipients)).toThrow(message);
  });
});
