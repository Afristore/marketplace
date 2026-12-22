/**
 * lib/splitter.ts contract calls (#1507, #1508):
 * - the pending balance is an i128, kept as a bigint, with the splitter's own token;
 * - `distribute` is called with the splitter's token rather than a hardcoded one;
 * - `initialize` gets shares as a Vec<u32> of basis points, checked before deploying.
 */
import { Address, Keypair, nativeToScVal, scValToNative, xdr } from "@stellar/stellar-sdk";
import { SUPPORTED_TOKENS } from "@/config/tokens";
import {
  buildInitializeArgs,
  deployRoyaltySplitter,
  distributeRoyalties,
  getPendingBalance,
  getSplitterToken,
} from "@/lib/splitter";

const mockInvokeContract = jest.fn();
const mockSubmitTransaction = jest.fn();
jest.mock("@/lib/contract", () => ({
  invokeContract: (...args: unknown[]) => mockInvokeContract(...args),
  submitTransaction: (...args: unknown[]) => mockSubmitTransaction(...args),
}));

const USER = Keypair.random().publicKey();
const CO_CREATOR = Keypair.random().publicKey();
const SPLITTER = Address.contract(Buffer.alloc(32, 1)).toString();
const CUSTOM_TOKEN = Address.contract(Buffer.alloc(32, 7)).toString();
const KNOWN = SUPPORTED_TOKENS[0];

/** Routes invokeContract calls by method name to canned ScVal results. */
function contractReturns(results: Record<string, xdr.ScVal | Error>) {
  mockInvokeContract.mockImplementation(async (_pk: string, method: string) => {
    const result = results[method];
    if (result === undefined) throw new Error(`unexpected call: ${method}`);
    if (result instanceof Error) throw result;
    return result;
  });
}

const addressVal = (address: string) => new Address(address).toScVal();
const i128 = (value: bigint) => nativeToScVal(value, { type: "i128" });

beforeEach(() => {
  mockInvokeContract.mockReset();
  mockSubmitTransaction.mockReset();
});

describe("getPendingBalance (#1507)", () => {
  it("returns the i128 balance as a bigint, beyond Number.MAX_SAFE_INTEGER without loss", async () => {
    const huge = 123_456_789_012_345_678_901n;
    contractReturns({ get_token: addressVal(KNOWN.address), balance: i128(huge) });

    const balance = await getPendingBalance(SPLITTER, USER);

    expect(balance.amount).toBe(huge);
    expect(typeof balance.amount).toBe("bigint");
    // The balance is read from the splitter's token contract, for the splitter.
    const [, method, args, readOnly, contractId] = mockInvokeContract.mock.calls[1];
    expect(method).toBe("balance");
    expect(scValToNative(args[0])).toBe(SPLITTER);
    expect(readOnly).toBe(true);
    expect(contractId).toBe(KNOWN.address);
  });

  it("uses the app's config for a known token's symbol and decimals", async () => {
    contractReturns({ get_token: addressVal(KNOWN.address), balance: i128(5n) });

    const { token } = await getPendingBalance(SPLITTER, USER);

    expect(token).toEqual({ address: KNOWN.address, symbol: KNOWN.symbol, decimals: KNOWN.decimals });
    expect(mockInvokeContract.mock.calls.map((call) => call[1])).toEqual(["get_token", "balance"]);
  });

  it("asks an unknown token contract for its symbol and decimals", async () => {
    contractReturns({
      get_token: addressVal(CUSTOM_TOKEN),
      symbol: nativeToScVal("AFRO", { type: "string" }),
      decimals: nativeToScVal(6, { type: "u32" }),
      balance: i128(2_500_000n),
    });

    const { amount, token } = await getPendingBalance(SPLITTER, USER);

    expect(amount).toBe(2_500_000n);
    expect(token).toEqual({ address: CUSTOM_TOKEN, symbol: "AFRO", decimals: 6 });
  });

  it('shows the native asset contract\'s "native" symbol as XLM', async () => {
    contractReturns({
      get_token: addressVal(CUSTOM_TOKEN),
      symbol: nativeToScVal("native", { type: "string" }),
      decimals: nativeToScVal(7, { type: "u32" }),
    });

    expect((await getSplitterToken(SPLITTER, USER)).symbol).toBe("XLM");
  });

  it("falls back to a short address and 7 decimals when the token cannot describe itself", async () => {
    contractReturns({
      get_token: addressVal(CUSTOM_TOKEN),
      symbol: new Error("no symbol"),
      decimals: new Error("no decimals"),
    });

    expect(await getSplitterToken(SPLITTER, USER)).toEqual({
      address: CUSTOM_TOKEN,
      symbol: `${CUSTOM_TOKEN.slice(0, 4)}…${CUSTOM_TOKEN.slice(-4)}`,
      decimals: 7,
    });
  });

  it("still requires a public key", async () => {
    await expect(getPendingBalance(SPLITTER)).rejects.toThrow(
      "Public key is required to fetch pending balance",
    );
    expect(mockInvokeContract).not.toHaveBeenCalled();
  });
});

describe("distributeRoyalties", () => {
  it("distributes in the token passed in", async () => {
    mockInvokeContract.mockResolvedValue(xdr.ScVal.scvVoid());

    await distributeRoyalties(USER, SPLITTER, CUSTOM_TOKEN);

    expect(mockInvokeContract).toHaveBeenCalledTimes(1);
    const [caller, method, args, readOnly, contractId] = mockInvokeContract.mock.calls[0];
    expect([caller, method, readOnly, contractId]).toEqual([USER, "distribute", false, SPLITTER]);
    expect(args.map(scValToNative)).toEqual([CUSTOM_TOKEN, USER]);
  });

  it("reads the splitter's token when none is passed, instead of assuming USDC", async () => {
    contractReturns({
      get_token: addressVal(CUSTOM_TOKEN),
      symbol: nativeToScVal("AFRO", { type: "string" }),
      decimals: nativeToScVal(7, { type: "u32" }),
      distribute: xdr.ScVal.scvVoid(),
    });

    await distributeRoyalties(USER, SPLITTER);

    const distributeCall = mockInvokeContract.mock.calls.find((call) => call[1] === "distribute");
    expect(scValToNative(distributeCall![2][0])).toBe(CUSTOM_TOKEN);
  });
});

describe("initialize arguments (#1508)", () => {
  it("encodes shares as a Vec<u32> of basis points in beneficiary order", () => {
    const recipients = [
      { address: USER, shareBps: 3_333 },
      { address: CO_CREATOR, shareBps: 6_667 },
    ];

    const [token, beneficiaries, shares] = buildInitializeArgs(KNOWN.address, recipients);

    expect(scValToNative(token)).toBe(KNOWN.address);
    expect(scValToNative(beneficiaries)).toEqual([USER, CO_CREATOR]);
    expect(shares.switch().name).toBe("scvVec");
    expect(shares.vec()!.map((v) => v.switch().name)).toEqual(["scvU32", "scvU32"]);
    expect(shares.vec()!.map((v) => v.u32())).toEqual([3_333, 6_667]);
  });

  it("refuses an invalid split before deploying anything", async () => {
    await expect(
      deployRoyaltySplitter(USER, [
        { address: USER, shareBps: 3_300 },
        { address: CO_CREATOR, shareBps: 6_600 },
      ]),
    ).rejects.toThrow("Beneficiary shares must total 10000 basis points (got 9900).");
    expect(mockSubmitTransaction).not.toHaveBeenCalled();
    expect(mockInvokeContract).not.toHaveBeenCalled();
  });
});
