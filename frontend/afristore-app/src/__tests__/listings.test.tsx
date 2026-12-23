import React from "react";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import ListingInteractiveArea from "@/app/listings/[id]/ListingInteractiveArea";
import type { Listing, Auction } from "@/lib/contract";

const mockBuy = jest.fn();
const mockBid = jest.fn();
const mockMakeOffer = jest.fn();
const mockRefreshOffers = jest.fn();
const mockGetListing = jest.fn<Promise<Listing>, [number]>(() =>
  Promise.reject(new Error("Not found")),
);
const mockGetAuction = jest.fn<Promise<Auction>, [number]>(() =>
  Promise.reject(new Error("Not found")),
);
let mockPublicKey: string | null = null;

// Mock the dependencies
jest.mock("@/context/WalletContext", () => ({
  useWalletContext: () => ({
    publicKey: mockPublicKey,
    isConnected: Boolean(mockPublicKey),
    isWrongNetwork: false,
  }),
}));

jest.mock("next/navigation", () => ({
  useParams: () => ({ id: "9999" }),
  useRouter: () => ({ push: jest.fn() }),
}));

jest.mock("@/lib/contract", () => ({
  getListing: (id: number) => mockGetListing(id),
  getAuction: (id: number) => mockGetAuction(id),
  stroopsToXlm: (s: unknown) => String(Number(s ?? 0) / 10_000_000),
}));

jest.mock("@/hooks/useMarketplace", () => ({
  useBuyArtwork: () => ({ buy: mockBuy, isBuying: false, error: null }),
}));

jest.mock("@/hooks/usePlaceBid", () => ({
  usePlaceBid: () => ({ bid: mockBid, isBidding: false, error: null }),
}));

jest.mock("@/hooks/useOffers", () => ({
  useListingOffers: () => ({
    offers: [],
    isLoading: false,
    refresh: mockRefreshOffers,
  }),
  useMakeOffer: () => ({
    make: mockMakeOffer,
    isOffering: false,
    error: null,
  }),
}));

jest.mock("@/hooks/useUserActivity", () => ({
  useListingActivity: () => ({ activities: [], isLoading: false }),
}));

const BASE_LISTING: Listing = {
  listing_id: 1,
  artist: "GARTIST1234567890",
  owner: null,
  collection: "CCOLLECTION",
  token_id: 1,
  amount: 1,
  price: 100_000_000n,
  currency: "XLM",
  token: "CTOKEN",
  metadata_cid: "QmTest",
  status: "Active",
  recipients: [],
  created_at: 1700000000,
};

const BASE_AUCTION: Auction = {
  auction_id: 2,
  creator: "GARTIST1234567890",
  collection: "CCOLLECTION",
  token_id: 2,
  amount: 1,
  token: "CTOKEN",
  metadata_cid: "QmAuction",
  reserve_price: 50_000_000n,
  highest_bid: 60_000_000n,
  highest_bidder: "GOTHER",
  end_time: Math.floor(Date.now() / 1000) + 3600,
  status: "Active",
  recipients: [],
  created_at: 1700000000,
};

describe("Regression Test: Invalid Listing IDs", () => {
  beforeEach(() => {
    jest.clearAllMocks();
    mockPublicKey = null;
  });

  it("renders empty interactive area for null listing and auction", async () => {
    render(
      <ListingInteractiveArea
        id="9999"
        listing={null}
        auction={null}
        metadata={null}
      />,
    );

    // With no listing/auction the interactive area renders without crashing
    await waitFor(() => {
      expect(screen.getByText(/details/i)).toBeInTheDocument();
    });
  });
});

describe("ListingInteractiveArea error handling (#1162)", () => {
  beforeEach(() => {
    jest.clearAllMocks();
    mockPublicKey = "GBUYER1234567890";
  });

  it("catches purchase rejection and displays readable inline error alert", async () => {
    mockBuy.mockRejectedValueOnce(new Error("User rejected transaction"));

    render(
      <ListingInteractiveArea
        id="1"
        listing={BASE_LISTING}
        auction={null}
        metadata={null}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /purchase artwork/i }));

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        /user rejected transaction/i,
      );
    });
  });

  it("catches listing refresh failure after buy without unhandled rejection", async () => {
    mockBuy.mockResolvedValueOnce(true);
    mockGetListing.mockRejectedValueOnce(new Error("Failed to refresh listing"));

    render(
      <ListingInteractiveArea
        id="1"
        listing={BASE_LISTING}
        auction={null}
        metadata={null}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /purchase artwork/i }));

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        /failed to refresh listing/i,
      );
    });
  });

  it("catches bid rejection and displays readable inline error alert", async () => {
    mockBid.mockRejectedValueOnce(new Error("Bid transaction failed"));

    render(
      <ListingInteractiveArea
        id="2"
        listing={null}
        auction={BASE_AUCTION}
        metadata={null}
      />,
    );

    fireEvent.change(screen.getByPlaceholderText(/bid amount/i), {
      target: { value: "10" },
    });
    const bidButtons = screen.getAllByRole("button");
    const bidButton = bidButtons.find(
      (btn) => !btn.hasAttribute("disabled") && btn.className.includes("bg-white"),
    );
    expect(bidButton).toBeDefined();
    fireEvent.click(bidButton!);

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        /bid transaction failed/i,
      );
    });
  });

  it("catches make offer rejection and displays readable inline error alert", async () => {
    mockMakeOffer.mockRejectedValueOnce(new Error("Offer signature rejected"));

    render(
      <ListingInteractiveArea
        id="1"
        listing={BASE_LISTING}
        auction={null}
        metadata={null}
      />,
    );

    fireEvent.change(screen.getByPlaceholderText(/offer amount/i), {
      target: { value: "5" },
    });
    fireEvent.click(screen.getByRole("button", { name: /make offer/i }));

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        /offer signature rejected/i,
      );
    });
  });
});
