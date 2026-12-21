-- Hot query path indexes (#1475)
CREATE INDEX "Listing_owner_idx" ON "Listing"("owner");
CREATE INDEX "Listing_collection_status_idx" ON "Listing"("collection", "status");
CREATE INDEX "Auction_status_idx" ON "Auction"("status");
CREATE INDEX "Auction_creator_idx" ON "Auction"("creator");
CREATE INDEX "Offer_offerer_idx" ON "Offer"("offerer");
CREATE INDEX "Offer_status_idx" ON "Offer"("status");
CREATE INDEX "MarketplaceEvent_ledgerTimestamp_idx" ON "MarketplaceEvent"("ledgerTimestamp");
