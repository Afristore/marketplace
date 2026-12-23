import React from "react";
import { render, screen, waitFor } from "@testing-library/react";

const mockGetAuction = jest.fn();
const mockGetAuctionBids = jest.fn();
const mockGetListingActivity = jest.fn();

jest.mock("next/navigation", () => ({
  useParams: () => ({ id: "7" }),
  useRouter: () => ({ push: jest.fn() }),
}));

jest.mock("next/image", () => {
  return function MockImage(props: React.ImgHTMLAttributes<HTMLImageElement>) {
    // eslint-disable-next-line @next/next/no-img-element, jsx-a11y/alt-text
    return <img {...props} />;
  };
});

jest.mock("@/context/WalletContext", () => ({
  useWalletContext: () => ({
    publicKey: null,
    isConnected: false,
    isWrongNetwork: false,
  }),
}));

jest.mock("@/lib/contract", () => ({
  getAuction: (...args: unknown[]) => mockGetAuction(...args),
  stroopsToXlm: (v: bigint) => String(Number(v) / 10_000_000),
}));

jest.mock("@/lib/ipfs", () => ({
  fetchMetadata: jest.fn().mockResolvedValue({ title: "Rare Mask" }),
  cidToGatewayUrl: (uri: string) => uri,
}));

jest.mock("@/lib/indexer", () => ({
  getAuctionBids: (...args: unknown[]) => mockGetAuctionBids(...args),
  getListingActivity: (...args: unknown[]) => mockGetListingActivity(...args),
}));

jest.mock("@/hooks/usePlaceBid", () => ({
  usePlaceBid: () => ({ bid: jest.fn(), isBidding: false, error: null }),
}));

jest.mock("@/hooks/useAuctions", () => ({
  useFinalizeAuction: () => ({
    finalize: jest.fn(),
    isFinalizing: false,
    error: null,
  }),
}));

import AuctionDetailPage from "@/app/auctions/[id]/page";

describe("AuctionDetailPage (#1526)", () => {
  beforeEach(() => {
    jest.clearAllMocks();
    mockGetAuction.mockResolvedValue({
      auction_id: 7,
      creator: "GCREATOR123456",
      metadata_cid: "QmAuction",
      collection: "CCOL",
      token_id: 1,
      amount: 1,
      token: "CTOK",
      reserve_price: 10_000_000n,
      highest_bid: 20_000_000n,
      highest_bidder: "GBIDDER123456",
      end_time: Math.floor(Date.now() / 1000) + 3600,
      status: "Active",
      recipients: [],
      created_at: 100,
    });
    mockGetAuctionBids.mockResolvedValue([
      {
        id: "bid_1",
        type: "SALE",
        listing_id: 7,
        title: "Auction #7",
        price: "20000000",
        timestamp: Date.now(),
        from: "GBIDDER1234567890",
        to: "CCONTRACT",
        tx_hash: "ledger_150",
      },
    ]);
  });

  it("queries auction bid history via getAuctionBids instead of getListingActivity", async () => {
    render(<AuctionDetailPage />);

    await waitFor(() => {
      expect(mockGetAuctionBids).toHaveBeenCalledWith(7);
    });
    expect(mockGetListingActivity).not.toHaveBeenCalled();
    expect(await screen.findByText("Rare Mask")).toBeInTheDocument();
  });
});
