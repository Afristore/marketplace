/**
 * The display-currency setting applied to prices on screen (#1416):
 * ConvertedPrice (detail page, offers) and the checkout estimate.
 */
import React from "react";
import { render, screen, waitFor } from "@testing-library/react";
import { ConvertedPrice } from "@/components/ConvertedPrice";
import { CheckoutModal } from "@/components/CheckoutModal";
import type { Listing } from "@/lib/contract";

let mockCurrency = "XLM";
jest.mock("@/context/SettingsContext", () => ({
  useOptionalSettings: () => ({ settings: { currency: mockCurrency } }),
}));

const mockFetchDisplayRates = jest.fn();
jest.mock("@/lib/displayRates", () => ({
  fetchDisplayRates: () => mockFetchDisplayRates(),
}));

jest.mock("posthog-js", () => ({ capture: jest.fn() }));

const RATES = { xlmUsd: 0.12, eurPerUsd: 0.9, ngnPerUsd: 1500 };
const TEN_XLM = 100_000_000n;

function listing(overrides: Partial<Listing> = {}): Listing {
  return {
    listing_id: 1,
    artist: "GARTIST",
    collection: "CCOLLECTION",
    token_id: 1,
    amount: 1,
    price: TEN_XLM,
    currency: "XLM",
    token: "CNOTCONFIGURED",
    recipients: [],
    status: "Active",
    owner: null,
    created_at: 1,
    ...overrides,
  };
}

function renderCheckout(l: Listing) {
  return render(
    <CheckoutModal
      isOpen
      onClose={jest.fn()}
      listing={l}
      onCryptoPurchase={jest.fn()}
      isBuyingCrypto={false}
    />,
  );
}

beforeEach(() => {
  mockCurrency = "XLM";
  mockFetchDisplayRates.mockReset().mockResolvedValue(RATES);
});

describe("ConvertedPrice", () => {
  it("shows the price in the display currency", async () => {
    mockCurrency = "EUR";
    render(<ConvertedPrice amount={TEN_XLM} symbol="XLM" />);

    expect(await screen.findByTestId("converted-price")).toHaveTextContent("≈ €1.08");
  });

  it("renders nothing, and fetches no rates, when the price is already in that currency", () => {
    render(<ConvertedPrice amount={TEN_XLM} symbol="XLM" />);

    expect(screen.queryByTestId("converted-price")).not.toBeInTheDocument();
    expect(mockFetchDisplayRates).not.toHaveBeenCalled();
  });

  it("renders nothing when the needed rate is unavailable", async () => {
    mockCurrency = "NGN";
    mockFetchDisplayRates.mockResolvedValue({ xlmUsd: 0.12 });
    render(<ConvertedPrice amount={TEN_XLM} symbol="XLM" />);

    await waitFor(() => expect(mockFetchDisplayRates).toHaveBeenCalled());
    expect(screen.queryByTestId("converted-price")).not.toBeInTheDocument();
  });

  it("converts a USDC offer for a user who displays XLM", async () => {
    render(<ConvertedPrice amount={120_000_000n} symbol="USDC" />);

    expect(await screen.findByTestId("converted-price")).toHaveTextContent("≈ 100 XLM");
  });
});

describe("CheckoutModal with a display currency", () => {
  it("estimates the total in the display currency but charges in the listing's token", async () => {
    mockCurrency = "NGN";
    renderCheckout(listing());

    expect(await screen.findByTestId("checkout-estimate")).toHaveTextContent("≈ ₦1,800.00");
    expect(screen.getByText("Pay 10 XLM")).toBeInTheDocument();
  });

  it("labels a USDC listing in USDC instead of XLM", async () => {
    mockCurrency = "EUR";
    renderCheckout(listing({ price: 120_000_000n, currency: "USDC" }));

    expect(screen.getByText("Pay 12 USDC")).toBeInTheDocument();
    expect(await screen.findByTestId("checkout-estimate")).toHaveTextContent("≈ €10.80");
  });

  it("keeps the USD estimate when the display currency is the listing's token", () => {
    mockCurrency = "USDC";
    renderCheckout(listing({ price: 120_000_000n, currency: "USDC" }));

    expect(screen.getByTestId("checkout-estimate")).toHaveTextContent("~$12.00");
  });

  it("shows no estimate for a token without a known rate", () => {
    mockCurrency = "EUR";
    renderCheckout(listing({ currency: "AFRI" }));

    expect(screen.getByText("Pay 10 AFRI")).toBeInTheDocument();
    expect(screen.queryByTestId("checkout-estimate")).not.toBeInTheDocument();
  });
});
