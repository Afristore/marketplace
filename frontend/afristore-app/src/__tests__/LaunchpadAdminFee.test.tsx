/**
 * Launchpad admin platform fee (#1510): `parseInt` accepted "5.5" as 5 and
 * "500abc" as 500. Only whole numbers from 0 to 10 000 may be submitted.
 */
import React from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import LaunchpadAdminPage from "@/app/launchpad/admin/page";

const mockUpdateFee = jest.fn();
const mockRefreshStats = jest.fn();
jest.mock("@/hooks/useWallet", () => ({
  useWallet: () => ({ publicKey: "GADMIN" }),
}));
jest.mock("@/hooks/useLaunchpadAdmin", () => ({
  useLaunchpadAdminCheck: () => ({ isAdmin: true, isLoading: false }),
  useLaunchpadAdminStats: () => ({
    stats: { totalCollections: 0, platformFeeBps: 250, platformFeeReceiver: "GFEES" },
    isLoading: false,
    refresh: mockRefreshStats,
  }),
  useLaunchpadAdminActions: () => ({
    transferAdmin: jest.fn(),
    updateFee: mockUpdateFee,
    isProcessing: false,
    error: null,
  }),
}));
jest.mock("@/hooks/useLaunchpad", () => ({
  useLaunchpadCollections: () => ({ collections: [] }),
}));
jest.mock("@/components/ToastProvider", () => ({
  useToast: () => ({ pushToast: jest.fn() }),
}));

const RECEIVER = "GRECEIVERAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

async function submitFee(rawBps: string) {
  render(<LaunchpadAdminPage />);
  await userEvent.click(screen.getByRole("button", { name: /update fee/i }));
  await userEvent.type(screen.getByPlaceholderText("G..."), RECEIVER);
  // fireEvent sets the raw string, as a pasted or programmatic value would
  // arrive, without the browser's own number-input sanitising.
  fireEvent.change(screen.getByPlaceholderText("500"), { target: { value: rawBps } });
  await userEvent.click(screen.getByRole("button", { name: /^update$/i }));
}

beforeEach(() => {
  jest.clearAllMocks();
  mockUpdateFee.mockResolvedValue(true);
});

describe("Launchpad admin fee BPS", () => {
  it.each(["5.5", "500.0", "1e3", "-1", "10001"])(
    "rejects %p and does not send a transaction",
    async (rawBps) => {
      await submitFee(rawBps);

      expect(
        screen.getByText(
          "Fee BPS must be a whole number between 0 and 10000 (max 100%), with no decimals or other characters.",
        ),
      ).toBeInTheDocument();
      expect(mockUpdateFee).not.toHaveBeenCalled();
    },
  );

  it.each([
    ["0", 0],
    ["500", 500],
    ["10000", 10_000],
  ])("submits %p as %p bps", async (rawBps, bps) => {
    await submitFee(rawBps);

    await waitFor(() => expect(mockUpdateFee).toHaveBeenCalledWith(RECEIVER, bps));
    expect(mockRefreshStats).toHaveBeenCalled();
  });

  it("limits the input to whole numbers", async () => {
    render(<LaunchpadAdminPage />);
    await userEvent.click(screen.getByRole("button", { name: /update fee/i }));

    const input = screen.getByPlaceholderText("500");
    expect(input).toHaveAttribute("step", "1");
    expect(input).toHaveAttribute("inputmode", "numeric");
  });
});
