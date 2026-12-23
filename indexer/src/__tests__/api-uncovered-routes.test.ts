/**
 * Indexer API routes that had no tests (#1491), exercised under the production
 * `/api` mount: lending listings with `?currency=`, lending config, staked NFTs,
 * wallet tokens and single auctions.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';
import express from 'express';
import request from 'supertest';

const mockPrisma = vi.hoisted(() => {
    const prisma = {
        listing: { findMany: vi.fn() },
        stakedNFT: { findMany: vi.fn(), count: vi.fn() },
        auction: { findUnique: vi.fn() },
        marketplaceEvent: { findMany: vi.fn() },
        lendingListing: { findMany: vi.fn(), count: vi.fn() },
        lendingConfig: { findUnique: vi.fn() },
        $transaction: vi.fn(async (ops: unknown) =>
            Array.isArray(ops) ? Promise.all(ops) : ops,
        ),
    };
    return prisma;
});

const mockRedis = vi.hoisted(() => ({
    isOpen: false,
    isReady: false,
    get: vi.fn(),
    set: vi.fn(),
    setEx: vi.fn(),
    on: vi.fn(),
}));

const mockResolveMetadataJson = vi.hoisted(() => vi.fn());

vi.mock('../db.js', () => ({ default: mockPrisma }));
vi.mock('../redis.js', () => ({ default: mockRedis }));
vi.mock('../ipfs.js', () => ({ resolveMetadataJson: mockResolveMetadataJson }));

import router from '../api/routes';

const app = express();
app.use(express.json());
app.use('/api', router);

const WALLET = 'GBORROWERAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
const COLLECTION = 'CCOLLECTIONAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';

beforeEach(() => {
    vi.clearAllMocks();
    mockRedis.isReady = false;
    mockRedis.get.mockResolvedValue(null);
    mockRedis.set.mockResolvedValue(undefined);
    mockRedis.setEx.mockResolvedValue(undefined);
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
});

// ── GET /api/lending/listings?currency= ──────────────────────────────────────

describe('GET /api/lending/listings?currency=', () => {
    const openListing = {
        listingId: 9n,
        lender: 'GLENDER',
        nftContract: COLLECTION,
        tokenId: 4n,
        declaredPriceUsd: '150.0000000',
        status: 'Open',
    };

    beforeEach(() => {
        mockPrisma.lendingListing.findMany.mockResolvedValue([openListing]);
        mockPrisma.lendingListing.count.mockResolvedValue(1);
    });

    it('accepts a currency without narrowing the query: offers carry no currency', async () => {
        const res = await request(app).get('/api/lending/listings?currency=CUSDC');

        expect(res.status).toBe(200);
        expect(res.body).toEqual({
            listings: [{ ...openListing, listingId: '9', tokenId: '4' }],
            total: 1,
        });
        // The borrower picks the collateral currency when borrowing, so the
        // listing query is the same with or without it.
        expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith({
            where: { status: 'Open' },
            take: 20,
            skip: 0,
            orderBy: { createdAtLedger: 'desc' },
        });
        expect(mockPrisma.lendingListing.count).toHaveBeenCalledWith({ where: { status: 'Open' } });
    });

    it('filters by collection contract alongside a currency', async () => {
        await request(app).get(`/api/lending/listings?collection=${COLLECTION}&currency=CUSDC`);

        expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith(
            expect.objectContaining({ where: { status: 'Open', nftContract: COLLECTION } }),
        );
    });

    it('clamps limit and offset', async () => {
        await request(app).get('/api/lending/listings?currency=CUSDC&limit=1000&offset=-5');
        expect(mockPrisma.lendingListing.findMany).toHaveBeenLastCalledWith(
            expect.objectContaining({ take: 100, skip: 0 }),
        );

        await request(app).get('/api/lending/listings?currency=CUSDC&limit=0&offset=99999');
        expect(mockPrisma.lendingListing.findMany).toHaveBeenLastCalledWith(
            expect.objectContaining({ take: 20, skip: 10_000 }),
        );
    });

    it('caches each currency under its own key', async () => {
        mockRedis.isReady = true;

        await request(app).get('/api/lending/listings?currency=CUSDC&limit=10');
        await request(app).get('/api/lending/listings?currency=CXLM&limit=10');

        expect(mockRedis.get).toHaveBeenCalledWith('lending:listings:undefined:CUSDC:10:0');
        expect(mockRedis.get).toHaveBeenCalledWith('lending:listings:undefined:CXLM:10:0');
        expect(mockRedis.setEx).toHaveBeenCalledWith(
            'lending:listings:undefined:CUSDC:10:0',
            300,
            JSON.stringify({ listings: [{ ...openListing, listingId: '9', tokenId: '4' }], total: 1 }),
        );
    });

    it('serves a cached response without querying the database', async () => {
        mockRedis.isReady = true;
        mockRedis.get.mockResolvedValue(JSON.stringify({ listings: [], total: 0 }));

        const res = await request(app).get('/api/lending/listings?currency=CUSDC');

        expect(res.body).toEqual({ listings: [], total: 0 });
        expect(mockPrisma.lendingListing.findMany).not.toHaveBeenCalled();
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.lendingListing.findMany.mockRejectedValue(new Error('DB down'));

        const res = await request(app).get('/api/lending/listings?currency=CUSDC');

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch lending listings' });
    });
});

// ── GET /api/lending/config ──────────────────────────────────────────────────

describe('GET /api/lending/config', () => {
    const lendingConfig = {
        id: 1,
        admin: 'GADMIN',
        feeReceiver: 'GFEES',
        platformFeeBps: 250,
        liquidatorFeeBps: 500,
        minBufferBps: 11000,
        maxBufferBps: 20000,
        minLiqThresholdBps: 10500,
        maxLiqThresholdBps: 15000,
        oracleAddress: 'CORACLE',
        maxPriceStalenessSecs: 3600n,
        updatedAtLedger: 812,
    };

    it('returns the singleton config with bigints as strings', async () => {
        mockPrisma.lendingConfig.findUnique.mockResolvedValue(lendingConfig);

        const res = await request(app).get('/api/lending/config');

        expect(res.status).toBe(200);
        expect(res.body).toEqual({ ...lendingConfig, maxPriceStalenessSecs: '3600' });
        expect(mockPrisma.lendingConfig.findUnique).toHaveBeenCalledWith({ where: { id: 1 } });
    });

    it('returns 404 before the config has been indexed', async () => {
        mockPrisma.lendingConfig.findUnique.mockResolvedValue(null);

        const res = await request(app).get('/api/lending/config');

        expect(res.status).toBe(404);
        expect(res.body).toEqual({ error: 'Lending config not found' });
    });

    it('caches the config and serves later requests from the cache', async () => {
        mockRedis.isReady = true;
        mockPrisma.lendingConfig.findUnique.mockResolvedValue(lendingConfig);

        await request(app).get('/api/lending/config');
        expect(mockRedis.setEx).toHaveBeenCalledWith(
            'lending:config',
            300,
            JSON.stringify({ ...lendingConfig, maxPriceStalenessSecs: '3600' }),
        );

        mockRedis.get.mockResolvedValue(JSON.stringify({ id: 1, platformFeeBps: 250 }));
        mockPrisma.lendingConfig.findUnique.mockClear();
        const cached = await request(app).get('/api/lending/config');

        expect(cached.body).toEqual({ id: 1, platformFeeBps: 250 });
        expect(mockPrisma.lendingConfig.findUnique).not.toHaveBeenCalled();
    });

    it('still answers from the database when the cache read fails', async () => {
        mockRedis.isReady = true;
        mockRedis.get.mockRejectedValue(new Error('Redis down'));
        mockPrisma.lendingConfig.findUnique.mockResolvedValue(lendingConfig);

        const res = await request(app).get('/api/lending/config');

        expect(res.status).toBe(200);
        expect(res.body.platformFeeBps).toBe(250);
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.lendingConfig.findUnique.mockRejectedValue(new Error('DB down'));

        const res = await request(app).get('/api/lending/config');

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch lending config' });
    });
});

// ── GET /api/wallets/:address/staked ─────────────────────────────────────────

describe('GET /api/wallets/:address/staked', () => {
    const stakedRow = {
        id: 1,
        owner: WALLET,
        tokenAddress: COLLECTION,
        tokenId: 12n,
        collection: COLLECTION,
        amount: 1,
        stakedAt: new Date('2026-11-01T00:00:00.000Z'),
        status: 'Active',
    };

    it('returns the wallet\'s active stakes, newest first, with a total', async () => {
        mockPrisma.stakedNFT.findMany.mockResolvedValue([stakedRow]);
        mockPrisma.stakedNFT.count.mockResolvedValue(1);

        const res = await request(app).get(`/api/wallets/${WALLET}/staked`);

        expect(res.status).toBe(200);
        expect(res.headers['x-total-count']).toBe('1');
        expect(res.body).toEqual({
            items: [{ ...stakedRow, tokenId: '12', stakedAt: '2026-11-01T00:00:00.000Z' }],
            total: 1,
        });
        expect(mockPrisma.stakedNFT.findMany).toHaveBeenCalledWith({
            where: { owner: WALLET, status: 'Active' },
            orderBy: { stakedAt: 'desc' },
            take: 100,
            skip: 0,
        });
        expect(mockPrisma.stakedNFT.count).toHaveBeenCalledWith({
            where: { owner: WALLET, status: 'Active' },
        });
    });

    it('pages with limit and offset, capped at 500 rows', async () => {
        mockPrisma.stakedNFT.findMany.mockResolvedValue([]);
        mockPrisma.stakedNFT.count.mockResolvedValue(0);

        await request(app).get(`/api/wallets/${WALLET}/staked?limit=900&offset=40`);

        expect(mockPrisma.stakedNFT.findMany).toHaveBeenCalledWith(
            expect.objectContaining({ take: 500, skip: 40 }),
        );
    });

    it('returns an empty page for a wallet with no stakes', async () => {
        mockPrisma.stakedNFT.findMany.mockResolvedValue([]);
        mockPrisma.stakedNFT.count.mockResolvedValue(0);

        const res = await request(app).get(`/api/wallets/${WALLET}/staked`);

        expect(res.status).toBe(200);
        expect(res.body).toEqual({ items: [], total: 0 });
        expect(res.headers['x-total-count']).toBe('0');
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.stakedNFT.findMany.mockRejectedValue(new Error('DB down'));
        mockPrisma.stakedNFT.count.mockResolvedValue(0);

        const res = await request(app).get(`/api/wallets/${WALLET}/staked`);

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch staked NFTs' });
    });
});

// ── GET /api/wallets/:address/tokens ─────────────────────────────────────────

describe('GET /api/wallets/:address/tokens', () => {
    const ownedListing = {
        listingId: 5n,
        artist: 'GARTIST',
        owner: WALLET,
        metadataCid: 'QmOwned',
        nftTokenId: 3n,
        createdAtLedger: 120,
        status: 'Sold',
    };

    it('maps owned listings to the snake_case fields clients read', async () => {
        mockPrisma.listing.findMany.mockResolvedValueOnce([ownedListing]);
        mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

        const res = await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(res.status).toBe(200);
        expect(res.body).toEqual({
            ownedListings: [
                {
                    ...ownedListing,
                    listingId: '5',
                    nftTokenId: '3',
                    listing_id: '5',
                    metadata_cid: 'QmOwned',
                    token_id: '3',
                    created_at: 120,
                },
            ],
            stakedNFTs: [],
        });
        expect(mockPrisma.listing.findMany).toHaveBeenCalledWith({ where: { owner: WALLET } });
        expect(mockPrisma.stakedNFT.findMany).toHaveBeenCalledWith({ where: { owner: WALLET } });
    });

    it('skips the metadata lookup when the wallet has nothing staked', async () => {
        mockPrisma.listing.findMany.mockResolvedValueOnce([]);
        mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

        await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(mockPrisma.listing.findMany).toHaveBeenCalledTimes(1);
        expect(mockResolveMetadataJson).not.toHaveBeenCalled();
    });

    it('matches staked NFTs to listings by collection or token address', async () => {
        const staked = {
            owner: WALLET,
            tokenAddress: 'CTOKENADDR',
            collection: COLLECTION,
            tokenId: 8n,
            status: 'Active',
        };
        mockPrisma.listing.findMany
            .mockResolvedValueOnce([])
            .mockResolvedValueOnce([
                { collection: 'CTOKENADDR', nftTokenId: 8n, metadataCid: null, title: 'Indexed title' },
            ]);
        mockPrisma.stakedNFT.findMany.mockResolvedValue([staked]);

        const res = await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(mockPrisma.listing.findMany).toHaveBeenLastCalledWith({
            where: {
                OR: [
                    { collection: COLLECTION, nftTokenId: 8n },
                    { collection: 'CTOKENADDR', nftTokenId: 8n },
                ],
            },
            orderBy: { updatedAtLedger: 'desc' },
        });
        // No metadata CID: the listing title is used and IPFS is not queried.
        expect(res.body.stakedNFTs).toEqual([
            { ...staked, tokenId: '8', name: 'Indexed title' },
        ]);
        expect(mockResolveMetadataJson).not.toHaveBeenCalled();
    });

    it('leaves name and image unset for a staked NFT with no indexed listing', async () => {
        mockPrisma.listing.findMany.mockResolvedValueOnce([]).mockResolvedValueOnce([]);
        mockPrisma.stakedNFT.findMany.mockResolvedValue([
            { owner: WALLET, tokenAddress: COLLECTION, collection: COLLECTION, tokenId: 1n },
        ]);

        const res = await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(res.status).toBe(200);
        expect(res.body.stakedNFTs[0]).not.toHaveProperty('name');
        expect(res.body.stakedNFTs[0]).not.toHaveProperty('image');
    });

    it('serves IPFS metadata from the cache when present', async () => {
        mockPrisma.listing.findMany
            .mockResolvedValueOnce([])
            .mockResolvedValueOnce([
                { collection: COLLECTION, nftTokenId: 2n, metadataCid: 'QmCached', title: 'Old' },
            ]);
        mockPrisma.stakedNFT.findMany.mockResolvedValue([
            { owner: WALLET, tokenAddress: COLLECTION, collection: COLLECTION, tokenId: 2n },
        ]);
        mockRedis.get.mockResolvedValue(JSON.stringify({ title: 'Cached title', image: 'ipfs://QmImg' }));

        const res = await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(mockRedis.get).toHaveBeenCalledWith('listing-metadata:QmCached');
        expect(mockResolveMetadataJson).not.toHaveBeenCalled();
        expect(res.body.stakedNFTs[0]).toEqual(
            expect.objectContaining({ name: 'Cached title', image: 'ipfs://QmImg' }),
        );
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.listing.findMany.mockRejectedValue(new Error('DB down'));
        mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

        const res = await request(app).get(`/api/wallets/${WALLET}/tokens`);

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch tokens' });
    });
});

// ── GET /api/auctions/:id ────────────────────────────────────────────────────

describe('GET /api/auctions/:id', () => {
    it('returns the auction with bigints as strings', async () => {
        mockPrisma.auction.findUnique.mockResolvedValue({
            auctionId: 17n,
            creator: 'GCREATOR',
            reservePrice: '50000000',
            highestBid: '75000000',
            nftTokenId: 4n,
            status: 'Active',
        });

        const res = await request(app).get('/api/auctions/17');

        expect(res.status).toBe(200);
        expect(res.body).toEqual({
            auctionId: '17',
            creator: 'GCREATOR',
            reservePrice: '50000000',
            highestBid: '75000000',
            nftTokenId: '4',
            status: 'Active',
        });
        expect(mockPrisma.auction.findUnique).toHaveBeenCalledWith({ where: { auctionId: 17n } });
    });

    it('looks up IDs beyond Number.MAX_SAFE_INTEGER exactly', async () => {
        mockPrisma.auction.findUnique.mockResolvedValue(null);

        await request(app).get('/api/auctions/9007199254740993');

        expect(mockPrisma.auction.findUnique).toHaveBeenCalledWith({
            where: { auctionId: 9007199254740993n },
        });
    });

    it.each(['abc', '-1', '1.5', '1e3', '0x10'])('rejects the malformed ID %s with 400', async (id) => {
        const res = await request(app).get(`/api/auctions/${id}`);

        expect(res.status).toBe(400);
        expect(res.body).toEqual({ error: 'Invalid ID format' });
        expect(mockPrisma.auction.findUnique).not.toHaveBeenCalled();
    });

    it('returns 404 for an unknown auction', async () => {
        mockPrisma.auction.findUnique.mockResolvedValue(null);

        const res = await request(app).get('/api/auctions/404');

        expect(res.status).toBe(404);
        expect(res.body).toEqual({ error: 'Auction not found' });
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.auction.findUnique.mockRejectedValue(new Error('DB down'));

        const res = await request(app).get('/api/auctions/1');

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch auction' });
    });
});

// ── GET /api/auctions/:id/bids (#1526) ───────────────────────────────────────

describe('GET /api/auctions/:id/bids', () => {
    it('returns only BID_PLACED events for the auction ordered newest first', async () => {
        mockPrisma.marketplaceEvent.findMany.mockResolvedValue([
            {
                id: 5,
                listingId: 17n,
                eventType: 'BID_PLACED',
                actor: 'GBIDDER',
                data: { auction_id: '17', bidder: 'GBIDDER', bid_amount: '75000000' },
                ledgerSequence: 200,
            },
        ]);

        const res = await request(app).get('/api/auctions/17/bids');

        expect(res.status).toBe(200);
        expect(res.body).toEqual([
            {
                id: 5,
                listingId: '17',
                eventType: 'BID_PLACED',
                actor: 'GBIDDER',
                data: { auction_id: '17', bidder: 'GBIDDER', bid_amount: '75000000' },
                ledgerSequence: 200,
            },
        ]);
        expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith({
            where: { listingId: 17n, eventType: 'BID_PLACED' },
            orderBy: { ledgerSequence: 'desc' },
        });
    });

    it.each(['abc', '-1', '1.5'])('rejects malformed auction ID %s with 400', async (id) => {
        const res = await request(app).get(`/api/auctions/${id}/bids`);

        expect(res.status).toBe(400);
        expect(res.body).toEqual({ error: 'Invalid ID format' });
        expect(mockPrisma.marketplaceEvent.findMany).not.toHaveBeenCalled();
    });

    it('returns 500 when the database fails', async () => {
        mockPrisma.marketplaceEvent.findMany.mockRejectedValue(new Error('DB down'));

        const res = await request(app).get('/api/auctions/1/bids');

        expect(res.status).toBe(500);
        expect(res.body).toEqual({ error: 'Failed to fetch auction bids' });
    });
});
