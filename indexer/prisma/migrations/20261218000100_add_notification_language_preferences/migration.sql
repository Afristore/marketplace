-- AlterTable
ALTER TABLE "UserPreferences" ADD COLUMN "offerUpdates" BOOLEAN NOT NULL DEFAULT true,
ADD COLUMN "auctionEndings" BOOLEAN NOT NULL DEFAULT true,
ADD COLUMN "language" TEXT NOT NULL DEFAULT 'en';
