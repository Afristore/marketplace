-- AlterTable
ALTER TABLE "Listing" ADD COLUMN "title" TEXT,
ADD COLUMN "description" TEXT,
ADD COLUMN "artistName" TEXT;

-- CreateIndex
CREATE INDEX "Listing_title_idx" ON "Listing"("title");
