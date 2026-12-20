/**
 * /dashboard/splitter form (#1508, #1509): what is validated is what is
 * deployed, in basis points, and repeated beneficiary addresses are rejected.
 */
import React from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import SplitterPage from "@/app/dashboard/splitter/page";

const mockDeploy = jest.fn();
jest.mock("@/hooks/useSplitter", () => ({
  useDeploySplitter: () => ({ deploy: mockDeploy, isDeploying: false, error: null }),
}));
jest.mock("@/context/WalletContext", () => ({
  useWalletContext: () => ({ publicKey: "GCREATOR", isConnected: true, isWrongNetwork: false }),
}));
jest.mock("@/components/WalletGuard", () => ({
  WalletGuard: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));
jest.mock("@/components/RoyaltiesDistributor", () => ({
  RoyaltiesDistributor: () => null,
}));
jest.mock("@/components/ToastProvider", () => ({
  useToast: () => ({ pushToast: jest.fn() }),
}));

const A = "GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNA";
const B = "GBBZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNB";
const C = "GCCZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWNC";

async function fillRows(rows: Array<[string, string]>) {
  for (let i = 1; i < rows.length; i++) {
    await userEvent.click(screen.getByRole("button", { name: /^add$/i }));
  }
  const addresses = screen.getAllByRole("textbox", { name: "Beneficiary address" });
  const shares = screen.getAllByRole("spinbutton", { name: "Share percentage" });
  for (const [i, [address, share]] of rows.entries()) {
    await userEvent.type(addresses[i], address);
    await userEvent.type(shares[i], share);
  }
}

const deployButton = () => screen.getByRole("button", { name: /deploy royalty splitter/i });

beforeEach(() => {
  mockDeploy.mockReset().mockResolvedValue("CDEPLOYED");
});

describe("SplitterPage", () => {
  it("deploys 33.33 / 33.33 / 33.34 as 3333 / 3333 / 3334 bps instead of truncating to 99% (#1508)", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "33.33"],
      [B, "33.33"],
      [C, "33.34"],
    ]);

    expect(screen.getByText("100%")).toBeInTheDocument();
    await userEvent.click(deployButton());

    await waitFor(() => expect(mockDeploy).toHaveBeenCalledTimes(1));
    expect(mockDeploy).toHaveBeenCalledWith([
      { address: A, shareBps: 3_333 },
      { address: B, shareBps: 3_333 },
      { address: C, shareBps: 3_334 },
    ]);
    expect(await screen.findByText("CDEPLOYED")).toBeInTheDocument();
  });

  it("shows the exact running total and blocks a 99.99% split", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "33.33"],
      [B, "33.33"],
      [C, "33.33"],
    ]);

    expect(screen.getByText("99.99%")).toBeInTheDocument();
    await userEvent.click(deployButton());

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Total percentages must equal exactly 100% (currently 99.99%).",
    );
    expect(mockDeploy).not.toHaveBeenCalled();
  });

  it("rejects more than two decimal places instead of rounding them", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "50.005"],
      [B, "49.995"],
    ]);

    await userEvent.click(deployButton());

    expect(screen.getByRole("alert")).toHaveTextContent(/up to two decimal places/);
    expect(mockDeploy).not.toHaveBeenCalled();
  });

  it("rejects a duplicate beneficiary address (#1509)", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "50"],
      [` ${A} `, "50"],
    ]);

    await userEvent.click(deployButton());

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Each beneficiary address can only be added once: GAAZ…CWNA appears more than once.",
    );
    expect(mockDeploy).not.toHaveBeenCalled();
  });

  it("clears the duplicate error once the address is corrected", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "50"],
      [A, "50"],
    ]);
    await userEvent.click(deployButton());
    expect(screen.getByRole("alert")).toBeInTheDocument();

    const second = screen.getAllByRole("textbox", { name: "Beneficiary address" })[1];
    await userEvent.clear(second);
    await userEvent.type(second, B);

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await userEvent.click(deployButton());
    await waitFor(() =>
      expect(mockDeploy).toHaveBeenCalledWith([
        { address: A, shareBps: 5_000 },
        { address: B, shareBps: 5_000 },
      ]),
    );
  });

  it("rejects a 0% share, which the contract refuses", async () => {
    render(<SplitterPage />);
    await fillRows([
      [A, "100"],
      [B, "0"],
    ]);

    await userEvent.click(deployButton());

    expect(screen.getByRole("alert")).toHaveTextContent(/more than 0 and at most 100/);
    expect(mockDeploy).not.toHaveBeenCalled();
  });
});
