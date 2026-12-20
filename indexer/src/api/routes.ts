import { Router, Request, Response } from 'express';
import axios from 'axios';
import prisma from '../db.js';
import redis from '../redis.js';
import { cacheMiddleware } from './cache-middleware.js';
import { strictRateLimiter } from './rate-limit-middleware.js';
import lendingRoutes from './lending.js';

// ── Server-Sent Events ───────────────────────────────────────

type SseClient = {
    res: Response;
    /** When set, only events involving this wallet are forwarded. */
    address?: string;
};

const sseClients = new Set<SseClient>();

/** JSON payload keys that identify a party to an event. */
const EVENT_PARTY_KEYS = [
    'buyer',
    'artist',
    'offerer',
    'bidder',
    'winner',
    'creator',
    'recipient',
] as const;

/**
 * Returns true when `address` is the event actor or a recipient/party
 * referenced in the event payload (mirrors /wallets/:address/activity).
 */
export function eventMatchesWallet(event: any, address: string): boolean {
    if (!address) return false;
    if (event?.actor === address) return true;
    if (event?.recipient === address) return true;

    const data = event?.data;
    if (!data || typeof data !== 'object') return false;

    for (const key of EVENT_PARTY_KEYS) {
        if ((data as Record<string, unknown>)[key] === address) return true;
    }

    if (Array.isArray(data.recipients)) {
        for (const r of data.recipients) {
            if (r === address) return true;
            if (r && typeof r === 'object' && (r as { address?: string }).address === address) {
                return true;
            }
        }
    }

    return false;
}

/**
 * Broadcast a marketplace event to connected SSE clients.
 * Wallet-scoped clients only receive events that match their address.
 */
export function emitSSEEvent(event: any) {
    if (sseClients.size === 0) return;
    const data = `data: ${JSON.stringify(event, (_k, v) => typeof v === 'bigint' ? v.toString() : v)}\n\n`;
    for (const client of sseClients) {
        if (client.address && !eventMatchesWallet(event, client.address)) continue;
        try {
            client.res.write(data);
        } catch {
            sseClients.delete(client);
        }
    }
}

function attachSseClient(req: Request, res: Response, address?: string) {
    res.setHeader('Content-Type', 'text/event-stream');
    res.setHeader('Cache-Control', 'no-cache');
    res.setHeader('Connection', 'keep-alive');
    res.flushHeaders();

    const client: SseClient = { res, address };
    sseClients.add(client);

    const heartbeat = setInterval(() => {
        try {
            res.write(': heartbeat\n\n');
        } catch {
            clearInterval(heartbeat);
        }
    }, 30_000);

    req.on('close', () => {
        clearInterval(heartbeat);
        sseClients.delete(client);
    });
}

const router = Router();

/** GET /events/stream — subscribe to all marketplace events (explore refresh). */
router.get('/events/stream', (req: Request, res: Response) => {
    attachSseClient(req, res);
});

/** GET /wallets/:address/events — per-wallet SSE notifications (issue #468). */
router.get('/wallets/:address/events', (req: Request, res: Response) => {
    const address = req.params.address as string;
    attachSseClient(req, res, address);
});

const CACHE_TTL_SECONDS = parseInt(process.env.REDIS_CACHE_TTL_SECONDS || '30');

async function getCached<T>(key: string, ttl: number, fetcher: () => Promise<T>): Promise<T> {
    try {
        const cached = await redis.get(key);
        if (cached) return JSON.parse(cached) as T;
    } catch {
        // Redis unavailable — fall through to DB
    }
    const result = await fetcher();
    try {
        await redis.set(key, JSON.stringify(result), { EX: ttl });
    } catch {
        // ignore cache write failures
    }
    return result;
}

// Helper to serialize BigInts to strings for JSON
const serialize = (obj: any) =>
    JSON.parse(JSON.stringify(obj, (key, value) =>
        typeof value === 'bigint' ? value.toString() : value
    ));

const mapListing = (l: any) => {
    if (!l) return l;
    return {
        ...l,
        listing_id: l.listingId,
        metadata_cid: l.metadataCid,
        token_id: l.nftTokenId,
        created_at: l.createdAtLedger,
    };
};

const mapAuction = (a: any) => {
    if (!a) return a;
    return {
        ...a,
        auction_id: a.auctionId,
        metadata_cid: a.metadataCid,
        token_id: a.nftTokenId,
        created_at: a.createdAtLedger,
        reserve_price: a.reservePrice,
        highest_bid: a.highestBid,
        highest_bidder: a.highestBidder,
        end_time: a.endTime,
    };
};

// Normalise IPFS gateway — always ensure it ends with /
function normaliseGateway(gateway: string): string {
    return gateway.endsWith('/') ? gateway : `${gateway}/`;
}

const LISTINGS_SORT_ORDER_BY = new Map<string, any>([
    ['newest', { createdAtLedger: 'desc' }],
    ['oldest', { createdAtLedger: 'asc' }],
    ['price_asc', { price: 'asc' }],
    ['price_desc', { price: 'desc' }],
]);

// GET /listings?artist=&owner=&status=&category=&minPrice=&maxPrice=&search=&sort=&limit=&offset=
router.get('/listings', async (req: Request, res: Response) => {
    const { artist, owner, status, category, limit, offset, minPrice, maxPrice, search, sort } = req.query;
    try {
        if (sort && !LISTINGS_SORT_ORDER_BY.has(sort as string)) {
            return res.status(400).json({
                error: `Invalid sort value. Use ${[...LISTINGS_SORT_ORDER_BY.keys()].join(', ')}.`,
            });
        }

        const where: any = {};
        if (artist) where.artist = artist as string;
        if (owner) where.owner = owner as string;
        if (status) where.status = status as string;
        if (category) where.category = category as string;

        if (minPrice || maxPrice) {
            where.price = {};
            if (minPrice) where.price.gte = minPrice as string;
            if (maxPrice) where.price.lte = maxPrice as string;
        }

        // Search against artist address or collection
        if (search) {
            const q = search as string;
            where.OR = [
                { artist: { contains: q, mode: 'insensitive' } },
                { collection: { contains: q, mode: 'insensitive' } },
            ];
        }

        const take = Number(limit) > 0 ? Math.min(Number(limit), 1000) : 50;
        const rawOffset = Number(offset || 0);
        const skip = Number.isFinite(rawOffset) && rawOffset > 0
            ? Math.min(rawOffset, 10_000)
            : undefined;

        const [results, total] = await prisma.$transaction([
            prisma.listing.findMany({
                where,
                orderBy: LISTINGS_SORT_ORDER_BY.get(sort as string) ?? { updatedAtLedger: 'desc' },
                take,
                skip,
            }),
            prisma.listing.count({ where }),
        ]);
        return res.json({ listings: serialize(results.map(mapListing)), total });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch listings' });
    }
});

// GET /listings/:id — single listing with metadata (if available)
router.get('/listings/:id', async (req: Request, res: Response) => {
    const { id } = req.params;
    try {
        const listing = await prisma.listing.findUnique({
            where: { listingId: BigInt(id as string) },
        });
        if (!listing) return res.status(404).json({ error: 'Listing not found' });

        const out: any = serialize(mapListing(listing));
        return res.json(out);
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch listing details' });
    }
});

// GET /listings/:id/history — full event timeline for a single listing
router.get('/listings/:id/history', async (req: Request, res: Response) => {
    const id = req.params.id as string;
    if (!/^\d+$/.test(id)) {
        return res.status(400).json({ error: 'Invalid ID format' });
    }
    try {
        const results = await prisma.marketplaceEvent.findMany({
            where: { listingId: BigInt(id) },
            orderBy: { ledgerSequence: 'asc' },
        });
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch listing history' });
    }
});

// GET /auctions — all active or finished auctions
router.get('/auctions', async (req: Request, res: Response) => {
    const { creator, status } = req.query;
    try {
        const where: any = {};
        if (creator) where.creator = creator as string;
        if (status) where.status = status as string;

        const results = await prisma.auction.findMany({
            where,
            orderBy: { updatedAtLedger: 'desc' },
        });
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch auctions' });
    }
});

// GET /auctions/:id — a single auction by ID
router.get('/auctions/:id', async (req: Request, res: Response) => {
    const id = req.params.id as string;
    if (!/^\d+$/.test(id)) {
        return res.status(400).json({ error: 'Invalid ID format' });
    }
    try {
        const result = await prisma.auction.findUnique({
            where: { auctionId: BigInt(id) },
        });
        if (!result) {
            return res.status(404).json({ error: 'Auction not found' });
        }
        res.json(serialize(result));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch auction' });
    }
});

// GET /offers — all offers for a listing
router.get('/offers', async (req: Request, res: Response) => {
    const { listing_id } = req.query;
    try {
        const where: any = {};
        if (listing_id) {
            if (!/^\d+$/.test(listing_id as string)) {
                return res.status(400).json({ error: 'Invalid listing_id format' });
            }
            where.listingId = BigInt(listing_id as string);
        }

        const results = await prisma.offer.findMany({
            where,
            orderBy: { updatedAtLedger: 'desc' },
        });
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch offers' });
    }
});

// GET /activity/recent — latest sales and listings across the marketplace
// Cache for 30 seconds to handle traffic spikes
router.get('/activity/recent', cacheMiddleware(30), async (req: Request, res: Response) => {
    try {
        const results = await getCached('activity:recent', CACHE_TTL_SECONDS, () =>
            prisma.marketplaceEvent.findMany({
                take: 20,
                orderBy: { ledgerSequence: 'desc' },
            })
        );
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch recent activity' });
    }
});


// GET /collections — all deployed collections
// Cache for 60 seconds to handle traffic spikes
router.get('/collections', cacheMiddleware(60), async (req: Request, res: Response) => {
    const { kind, creator } = req.query;
    try {
        const where: any = {};
        if (kind)    where.kind    = kind as string;
        if (creator) where.creator = creator as string;
        const cacheKey = `collections:${kind ?? ''}:${creator ?? ''}`;
        const results = await getCached(cacheKey, CACHE_TTL_SECONDS, () =>
            prisma.collection.findMany({
                where,
                orderBy: { deployedAtLedger: 'desc' },
            })
        );
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch collections' });
    }
});

// GET /creators/:address/collections — collections deployed by a creator
router.get('/creators/:address/collections', async (req: Request, res: Response) => {
    const { address } = req.params;
    try {
        const results = await prisma.collection.findMany({
            where: { creator: address as string },
            orderBy: { deployedAtLedger: 'desc' },
        });
        res.json(serialize(results));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch creator collections' });
    }
});

// GET /wallets/:address/staked — active staked NFTs for a wallet
router.get('/wallets/:address/staked', async (req: Request, res: Response) => {
  const { address } = req.params;
  try {
    const staked = await prisma.stakedNFT.findMany({
      where: { owner: address as string, status: 'Active' },
      orderBy: { stakedAt: 'desc' },
    });
    res.json(serialize(staked));
  } catch (err) {
    console.error('Error details:', err);
    res.status(500).json({ error: 'Failed to fetch staked NFTs' });
  }
});

// GET /wallets/:address/activity — events relevant to a Stellar account
router.get('/wallets/:address/activity', strictRateLimiter, async (req: Request, res: Response) => {
    const address = req.params.address as string;
    const take = Math.min(parseInt(String(req.query.limit || '50'), 10) || 50, 200);
    try {
        const jsonKeys = ['buyer', 'artist', 'offerer', 'bidder', 'winner', 'creator'];
        const fromJson = jsonKeys.map((path) => ({
            data: { path: [path], equals: address },
        }));

        const events = await prisma.marketplaceEvent.findMany({
            where: {
                OR: [{ actor: address }, ...fromJson],
            },
            orderBy: { ledgerSequence: 'desc' },
            take,
        });

        res.json(serialize(events));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch wallet activity' });
    }
});

// GET /wallets/:address/royalty-stats — royalty income from resales (seller != original creator)
router.get('/wallets/:address/royalty-stats', strictRateLimiter, async (req: Request, res: Response) => {
    const { address } = req.params;
    try {
        const royaltyRows = await prisma.$queryRaw<Array<{ totalEarned: string; payoutCount: bigint; listingIds: bigint[] }>>`
                SELECT COALESCE(SUM(l.price * (r->>'percentage')::numeric / 10000), 0)::text AS "totalEarned",
                       COUNT(*)::bigint AS "payoutCount",
                       COALESCE(array_agg(DISTINCT l."listingId"), ARRAY[]::bigint[]) AS "listingIds"
                FROM "Listing" l
                CROSS JOIN LATERAL jsonb_array_elements(COALESCE(l.recipients, '[]'::jsonb)) r
                WHERE l.status = 'Sold' AND l.artist <> ${address}
                  AND r->>'address' = ${address}
            `;
        const payoutEvent = royaltyRows[0]?.listingIds.length
            ? await prisma.marketplaceEvent.findFirst({
                where: { eventType: 'ARTWORK_SOLD', listingId: { in: royaltyRows[0].listingIds } },
                orderBy: { ledgerTimestamp: 'desc' },
                select: { ledgerTimestamp: true },
            })
            : null;
        const totalEarned = Number(royaltyRows[0]?.totalEarned ?? 0);
        const payoutCount = Number(royaltyRows[0]?.payoutCount ?? 0);

        res.json({
            totalEarned: totalEarned.toFixed(7),
            payoutCount,
            lastPayout: payoutEvent?.ledgerTimestamp.getTime() ?? 0,
        });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch royalty stats' });
    }
});

// GET /stats — marketplace-wide aggregates with optional time-range filtering
// Query params:
//   from  — ISO 8601 date string (inclusive lower bound), e.g. 2024-01-01
//   to    — ISO 8601 date string (inclusive upper bound), e.g. 2024-12-31
//   range — shorthand: "day" | "week" | "month" (overrides from/to)
router.get('/stats', async (req: Request, res: Response) => {
    try {
        const { from, to, range } = req.query;

        // Resolve time window
        let dateFrom: Date | undefined;
        let dateTo: Date | undefined;

        if (range) {
            const now = new Date();
            dateTo = now;
            if (range === 'day') {
                dateFrom = new Date(now.getTime() - 24 * 60 * 60 * 1000);
            } else if (range === 'week') {
                dateFrom = new Date(now.getTime() - 7 * 24 * 60 * 60 * 1000);
            } else if (range === 'month') {
                dateFrom = new Date(now.getTime() - 30 * 24 * 60 * 60 * 1000);
            } else {
                return res.status(400).json({ error: 'Invalid range value. Use day, week, or month.' });
            }
        } else {
            if (from) {
                dateFrom = new Date(from as string);
                if (isNaN(dateFrom.getTime())) {
                    return res.status(400).json({ error: 'Invalid from date format. Use ISO 8601.' });
                }
            }
            if (to) {
                dateTo = new Date(to as string);
                if (isNaN(dateTo.getTime())) {
                    return res.status(400).json({ error: 'Invalid to date format. Use ISO 8601.' });
                }
            }
        }

        // Build ledgerTimestamp filter for time-ranged queries
        const eventTimeFilter: any = {};
        if (dateFrom) eventTimeFilter.gte = dateFrom;
        if (dateTo)   eventTimeFilter.lte = dateTo;
        const hasTimeFilter = Object.keys(eventTimeFilter).length > 0;

        // Unique active users — distinct actors across marketplace events
        const userFilter: any = hasTimeFilter
            ? { ledgerTimestamp: eventTimeFilter }
            : {};

        // Sales count within time window
        const salesFilter: any = { eventType: 'ARTWORK_SOLD' };
        if (hasTimeFilter) salesFilter.ledgerTimestamp = eventTimeFilter;

        // Run all aggregate reads atomically so stats cannot mix pre/post-write snapshots.
        const eventListingFilter: any = hasTimeFilter ? {
            listingId: { in: await prisma.marketplaceEvent.findMany({
                where: { eventType: 'LISTING_CREATED', ledgerTimestamp: eventTimeFilter },
                select: { listingId: true },
                distinct: ['listingId'],
            }).then(rows => rows.map(row => row.listingId).filter((id): id is bigint => id !== null)) },
        } : {};
        const [
            totalListings,
            activeListings,
            volumeResult,
            distinctActors,
            totalEvents,
            totalSales,
        ] = await prisma.$transaction([
            prisma.listing.count({ where: eventListingFilter }),
            prisma.listing.count({ where: { ...eventListingFilter, status: 'Active' } }),
            prisma.listing.aggregate({
                _sum: { price: true },
                where: { status: 'Sold', ...(hasTimeFilter ? { listingId: { in: (await prisma.marketplaceEvent.findMany({ where: salesFilter, select: { listingId: true }, distinct: ['listingId'] })).map(row => row.listingId).filter((id): id is bigint => id !== null) } } : {}) },
            }),
            hasTimeFilter
                ? prisma.$queryRaw<Array<{ count: bigint }>>`SELECT COUNT(DISTINCT actor)::bigint AS count FROM "MarketplaceEvent" WHERE "ledgerTimestamp" >= ${dateFrom ?? new Date(0)} AND "ledgerTimestamp" <= ${dateTo ?? new Date('9999-12-31')}`
                : prisma.$queryRaw<Array<{ count: bigint }>>`SELECT COUNT(DISTINCT actor)::bigint AS count FROM "MarketplaceEvent"`,
            prisma.marketplaceEvent.count({ where: userFilter }),
            prisma.marketplaceEvent.count({ where: salesFilter }),
        ]);

        const totalVolume = volumeResult._sum.price?.toString() ?? '0';
        const activeUsers = Number(distinctActors[0]?.count ?? 0);

        res.json({
            totalListings,
            activeListings,
            totalVolume,
            activeUsers,
            totalEvents,
            totalSales,
            ...(hasTimeFilter && {
                timeRange: {
                    from: dateFrom?.toISOString() ?? null,
                    to: dateTo?.toISOString() ?? null,
                },
            }),
        });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch stats' });
    }
});

// GET /wallets/:address/tokens — user's owned NFTs (from listings and staked)
router.get('/wallets/:address/tokens', async (req: Request, res: Response) => {
    const { address } = req.params;
    try {
        const [ownedListings, stakedNFTs] = await prisma.$transaction([
            prisma.listing.findMany({
                where: { owner: address as string },
            }),
            prisma.stakedNFT.findMany({
                where: { owner: address as string },
            }),
        ]);
        res.json({
            ownedListings: serialize(ownedListings.map(mapListing)),
            stakedNFTs: serialize(stakedNFTs),
        });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch tokens' });
    }
});

// GET /wallets/:address/portfolio — total portfolio value based on floor prices
router.get('/wallets/:address/portfolio', strictRateLimiter, async (req: Request, res: Response) => {
    const { address } = req.params;
    try {
        const { ownedListings, stakedNFTs, collectionFloorPrices, totalValue } =
            await prisma.$transaction(async (tx) => {
                // Owned NFTs from marketplace listings
                const ownedListings = await tx.listing.findMany({
                    where: { owner: address as string },
                    select: { collection: true },
                });

                // Active staked NFTs
                const stakedNFTs = await tx.stakedNFT.findMany({
                    where: { owner: address as string, status: 'Active' },
                    select: { collection: true },
                });

                // Unique collections across both owned and staked
                const collectionSet = new Set<string>();
                ownedListings.forEach(l => collectionSet.add(l.collection));
                stakedNFTs.forEach(s => collectionSet.add(s.collection));

                let totalValue = 0;
                const collectionFloorPrices: Record<string, string> = {};
                const collections = [...collectionSet];
                const floorRows = collections.length ? await tx.listing.groupBy({
                    by: ['collection'],
                    where: { collection: { in: collections }, status: 'Active' },
                    _min: { price: true },
                }) : [];
                const ownedCounts = new Map<string, number>();
                for (const item of [...ownedListings, ...stakedNFTs]) {
                    ownedCounts.set(item.collection, (ownedCounts.get(item.collection) ?? 0) + 1);
                }
                for (const row of floorRows) {
                    if (row._min.price == null) continue;
                    const fp = Number(row._min.price);
                    collectionFloorPrices[row.collection] = fp.toFixed(7);
                    totalValue += fp * (ownedCounts.get(row.collection) ?? 0);
                }

                return { ownedListings, stakedNFTs, collectionFloorPrices, totalValue };
            });

        res.json({
            totalValue: totalValue.toFixed(7),
            collectionFloorPrices,
            ownedCount: ownedListings.length + stakedNFTs.length,
        });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch portfolio' });
    }
});

// GET /lending/positions/:borrower — borrower's active and historical lending positions
router.get('/lending/positions/:borrower', async (req: Request, res: Response) => {
    const borrower = req.params.borrower as string;
    try {
        const positions = await prisma.lendingPosition.findMany({
            where: { borrower },
            orderBy: { createdAtLedger: 'desc' },
        });
        res.json(serialize(positions));
    } catch (err) {
        console.error('Error fetching lending positions for borrower', borrower, err);
        res.status(500).json({ error: 'Failed to fetch lending positions' });
    }
});

// GET /lending/positions/lender/:walletAddress — lender's funded positions
router.get('/lending/positions/lender/:walletAddress', async (req: Request, res: Response) => {
    const walletAddress = req.params.walletAddress as string;
    try {
        const positions = await prisma.lendingPosition.findMany({
            where: { lender: walletAddress },
            orderBy: { createdAtLedger: 'desc' },
        });
        res.json(serialize(positions));
    } catch (err) {
        console.error('Error fetching lending positions for lender', walletAddress, err);
        res.status(500).json({ error: 'Failed to fetch lending positions' });
    }
});

// GET /wallets/:address/preferences — user settings
router.get('/wallets/:address/preferences', async (req: Request, res: Response) => {
    const address = req.params.address as string;
    try {
        const preferences = await prisma.userPreferences.findUnique({
            where: { walletAddress: address },
        });
        res.json(preferences || {});
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch preferences' });
    }
});

// PUT /wallets/:address/preferences — update user settings
router.put('/wallets/:address/preferences', async (req: Request, res: Response) => {
    const address = req.params.address as string;
    const { theme, currency, priceAlerts } = req.body || {};
    try {
        const preferences = await prisma.userPreferences.upsert({
            where: { walletAddress: address },
            update: { 
                theme: theme !== undefined ? String(theme) : undefined, 
                currency: currency !== undefined ? String(currency) : undefined, 
                priceAlerts: priceAlerts !== undefined ? Boolean(priceAlerts) : undefined 
            },
            create: { 
                walletAddress: address, 
                theme: theme !== undefined ? String(theme) : "dark", 
                currency: currency !== undefined ? String(currency) : "XLM", 
                priceAlerts: priceAlerts !== undefined ? Boolean(priceAlerts) : false 
            },
        });
        res.json(preferences);
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to update preferences' });
    }
});

// GET /collections/:address/stats — volume, floor price, and total items for a collection
router.get('/collections/:address/stats', async (req: Request, res: Response) => {
    const address = req.params.address as string;
    try {
        const collection = await prisma.collection.findUnique({
            where: { contractAddress: address },
        });
        if (!collection) {
            return res.status(404).json({ error: 'Collection not found' });
        }

        const [volumeResult, floorResult, totalItems] = await prisma.$transaction([
            prisma.listing.aggregate({
                _sum: { price: true },
                where: { collection: address, status: 'Sold' },
            }),
            prisma.listing.aggregate({
                _min: { price: true },
                where: { collection: address, status: 'Active' },
            }),
            prisma.listing.count({
                where: { collection: address },
            }),
        ]);

        res.json({
            contractAddress: address,
            totalVolume: volumeResult?._sum?.price?.toString() ?? '0',
            floorPrice: floorResult?._min?.price?.toString() ?? null,
            totalItems,
        });
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch collection stats' });
    }
});

// GET /collections/:address — fetch a single collection by contract address
router.get('/collections/:address', async (req: Request, res: Response) => {
    const { address } = req.params;
    try {
        const collection = await prisma.collection.findUnique({
            where: { contractAddress: address as string },
        });
        if (!collection) {
            return res.status(404).json({ error: 'Collection not found' });
        }
        res.json(serialize(collection));
    } catch (err) {
        console.error('Error details:', err);
        res.status(500).json({ error: 'Failed to fetch collection' });
    }
});

// The app mounts this router at /api; preserve the position routes above.
router.use('/lending', lendingRoutes);
router.use(lendingRoutes);

export default router;
