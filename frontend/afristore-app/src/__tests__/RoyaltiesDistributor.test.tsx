/**
 * RoyaltiesDistributor (#1507): the pending balance is an i128 bigint. It used
 * to be divided by a number (`balance / 10_000_000`), which throws
 * "Cannot mix BigInt and other types", and was always labelled "XLM".
 */
import React from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RoyaltiesDistributor } from "@/components/RoyaltiesDistributor";
import type { PendingBalance } from "@/lib/splitter";

const mockGetPendingBalance = jest.fn();
const mockDistributeRoyalties = jest.fn();
jest.mock("@/lib/splitter", () => ({
  getPendingBalance: (...args: unknown[]) => mockGetPendingBalance(...args),
  distributeRoyalties: (...args: unknown[]) => mockDistributeRoyalties(...args),
  deployRoyaltySplitter: jest.fn(),
  getSplitterRecipients: jest.fn(),
}));

const mockPushToast = jest.fn();
jest.mock("@/components/ToastProvider", () => ({
  useToast: () => ({ pushToast: mockPushToast }),
}));

const USER = "GUSERAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SPLITTER = "CSPLITTERAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const OTHER_SPLITTER = "COTHERAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const USDC = { address: "CUSDCAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", symbol: "USDC", decimals: 7 };

const pending = (amount: bigint, token = USDC): PendingBalance => ({ amount, token });

async function loadBalance(address = SPLITTER) {
  await userEvent.click(screen.getByRole("button", { name: /enter splitter contract address/i }));
  await userEvent.type(screen.getByPlaceholderText(/enter contract address/i), address);
  await userEvent.click(screen.getByRole("button", { name: /load pending balance/i }));
}

beforeEach(() => {
  jest.clearAllMocks();
  mockDistributeRoyalties.mockResolvedValue(undefined);
});

describe("RoyaltiesDistributor", () => {
  it("shows a bigint balance in the splitter's token without throwing", async () => {
    mockGetPendingBalance.mockResolvedValue(pending(125_000_000n));
    render(<RoyaltiesDistributor userPublicKey={USER} />);

    await loadBalance();

    expect(await screen.findByText("12.5 USDC")).toBeInTheDocument();
    expect(screen.queryByText(/XLM/)).not.toBeInTheDocument();
    expect(mockGetPendingBalance).toHaveBeenCalledWith(SPLITTER, USER);
  });

  it("formats with the token's own decimals and keeps every digit of large balances", async () => {
    mockGetPendingBalance.mockResolvedValue(
      pending(123_456_789_012_345_678_901n, { address: "CAFRO", symbol: "AFRO", decimals: 6 }),
    );
    render(<RoyaltiesDistributor userPublicKey={USER} />);

    await loadBalance();

    expect(await screen.findByText("123456789012345.678901 AFRO")).toBeInTheDocument();
  });

  it("shows a zero balance as nothing to distribute", async () => {
    mockGetPendingBalance.mockResolvedValue(pending(0n));
    render(<RoyaltiesDistributor userPublicKey={USER} />);

    await loadBalance();

    expect(await screen.findByText("0 USDC")).toBeInTheDocument();
    expect(screen.getByText("No royalties pending distribution")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /distribute funds/i })).toBeDisabled();
  });

  it("distributes in the splitter's own token", async () => {
    mockGetPendingBalance.mockResolvedValue(pending(10_000_000n));
    render(<RoyaltiesDistributor userPublicKey={USER} />);
    await loadBalance();
    await screen.findByText("1 USDC");

    await userEvent.click(screen.getByRole("button", { name: /distribute funds/i }));

    await waitFor(() =>
      expect(mockDistributeRoyalties).toHaveBeenCalledWith(USER, SPLITTER, USDC.address),
    );
    expect(mockPushToast).toHaveBeenCalledWith("Royalties distributed successfully!", "success");
  });

  it("drops a loaded balance when the splitter address changes", async () => {
    mockGetPendingBalance.mockResolvedValue(pending(10_000_000n));
    render(<RoyaltiesDistributor userPublicKey={USER} />);
    await loadBalance();
    await screen.findByText("1 USDC");

    const input = screen.getByPlaceholderText(/enter contract address/i);
    await userEvent.clear(input);
    await userEvent.type(input, OTHER_SPLITTER);

    expect(screen.queryByText("1 USDC")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /distribute funds/i })).toBeDisabled();
  });
});
