import { describe, it, expect, vi, beforeEach } from 'vitest';
import express from 'express';
import { ipKeyGenerator } from 'express-rate-limit';
import request from 'supertest';
import { Keypair } from '@stellar/stellar-sdk';
import { strictRateLimiter } from '../api/rate-limit-middleware.js';

// ── Mock Prisma before importing the router ───────────────────────────────────

const mockPrisma = vi.hoisted(() => {
  const prisma = {
    listing: {
      findMany: vi.fn(),
      findUnique: vi.fn(),
      findFirst: vi.fn(),
      groupBy: vi.fn(),
      count: vi.fn(),
      aggregate: vi.fn(),
    },
    marketplaceEvent: {
      findMany: vi.fn(),
      findFirst: vi.fn(),
      count: vi.fn(),
    },
    stakedNFT: {
      findMany: vi.fn(),
      count: vi.fn().mockResolvedValue(0),
    },
    collection: {
      findMany: vi.fn(),
      findUnique: vi.fn(),
      count: vi.fn().mockResolvedValue(0),
    },
    auction: {
      findMany: vi.fn(),
      findUnique: vi.fn(),
      count: vi.fn().mockResolvedValue(0),
    },
    userPreferences: {
      findUnique: vi.fn(),
      upsert: vi.fn(),
    },
    lendingListing: {
      findMany: vi.fn(),
      count: vi.fn(),
    },
    lendingPosition: {
      findMany: vi.fn(),
      aggregate: vi.fn(),
      count: vi.fn(),
    },
    offer: {
      findMany: vi.fn(),
      count: vi.fn(),
    },
    $queryRaw: vi.fn(),
    // Array form: Promise.all(ops). Interactive form: callback(prisma).
    $transaction: vi.fn(async (arg: unknown) => {
      if (typeof arg === 'function') {
        return (arg as (tx: typeof prisma) => Promise<unknown>)(prisma);
      }
      if (Array.isArray(arg)) {
        return Promise.all(arg);
      }
      return arg;
    }),
  };
  return prisma;
});

const mockRedis = vi.hoisted(() => ({
  isOpen: false,
  isReady: false,
  get: vi.fn(),
  set: vi.fn().mockResolvedValue(undefined),
  setEx: vi.fn().mockResolvedValue(undefined),
  on: vi.fn(),
  connect: vi.fn().mockRejectedValue(new Error('No Redis')),
}));

vi.mock('../db', () => ({ default: mockPrisma }));
vi.mock('../redis.js', () => ({ default: mockRedis }));
const mockResolveMetadataJson = vi.hoisted(() => vi.fn());
vi.mock('../ipfs.js', () => ({ resolveMetadataJson: mockResolveMetadataJson }));

import router, { eventMatchesWallet } from '../api/routes';

// Build a minimal Express app with the router mounted at root
const app = express();
app.use(express.json());
app.use(router);

// Reset the actual middleware's loopback counters between independent API
// tests. Rate-limit behavior itself is covered by the dedicated suites.
beforeEach(() => {
  strictRateLimiter.resetKey(ipKeyGenerator('::ffff:127.0.0.1'));
  strictRateLimiter.resetKey(ipKeyGenerator('127.0.0.1'));
});

const walletKp = Keypair.random();
const WALLET = walletKp.publicKey();

function signChallenge(
  address: string = WALLET,
  kp: Keypair = walletKp,
  timestamp: number | null = Date.now(),
): { challenge: string; signature: string } {
  const timestampLine = timestamp === null ? '' : `\nTimestamp: ${timestamp}`;
  const challenge = `afristore-preferences-auth\nAddress: ${address}${timestampLine}`;
  const signature = kp.sign(Buffer.from(challenge, 'utf8')).toString('base64');
  return { challenge: encodeURIComponent(challenge), signature };
}

describe('lending endpoints under the production /api mount', () => {
  beforeEach(() => vi.clearAllMocks());

  it('serves open lending offers at /api/lending/listings rather than the marketplace endpoint', async () => {
    const mountedApp = express();
    mountedApp.use('/api', router);
    mockPrisma.lendingListing.findMany.mockResolvedValue([{ listingId: 3n, status: 'Open' }]);
    mockPrisma.lendingListing.count.mockResolvedValue(1);

    const response = await request(mountedApp).get('/api/lending/listings?limit=20&offset=0');

    expect(response.status).toBe(200);
    expect(response.body).toEqual({ listings: [{ listingId: '3', status: 'Open' }], total: 1 });
    expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith(expect.objectContaining({ where: { status: 'Open' }, take: 20 }));
    expect(mockPrisma.listing.findMany).not.toHaveBeenCalled();
  });

  it('preserves the borrower position array expected by the dashboard', async () => {
    const mountedApp = express();
    mountedApp.use('/api', router);
    mockPrisma.lendingPosition.findMany.mockResolvedValue([{ positionId: 7n, borrower: 'GBORROWER' }]);

    const response = await request(mountedApp).get('/api/lending/positions/GBORROWER');

    expect(response.status).toBe(200);
    expect(response.body).toEqual([{ positionId: '7', borrower: 'GBORROWER' }]);
    expect(mockPrisma.lendingPosition.findMany).toHaveBeenCalledWith(expect.objectContaining({ where: { borrower: 'GBORROWER' } }));
  });
});

// ── Sample fixtures ───────────────────────────────────────────────────────────

const sampleListing = {
  listingId: BigInt(1),
  artist: 'GABC123',
  owner: null,
  price: '10000000.0000000',
  currency: 'XLM',
  metadataCid: 'QmTest',
  token: 'CTOKEN',
  status: 'Active',
  royaltyBps: 500,
  createdAtLedger: 100,
  updatedAtLedger: 100,
};

const sampleEvent = {
  id: 1,
  listingId: BigInt(1),
  eventType: 'LISTING_CREATED',
  actor: 'GABC123',
  data: { price: '10000000' },
  ledgerSequence: 100,
  ledgerTimestamp: new Date('2024-01-01T00:00:00Z'),
};

// ── GET /listings ─────────────────────────────────────────────────────────────

describe('GET /listings', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns all listings as JSON', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([sampleListing]);
    mockPrisma.listing.count.mockResolvedValue(1);

    const res = await request(app).get('/listings');

    expect(res.status).toBe(200);
    expect(Array.isArray(res.body.listings)).toBe(true);
    expect(res.body.listings).toHaveLength(1);
    // BigInt was serialised to string
    expect(res.body.listings[0].listingId).toBe('1');
    expect(res.body.listings[0].artist).toBe('GABC123');
    expect(res.body.listings[0].status).toBe('Active');
    expect(res.body.total).toBe(1);
  });

  it('filters by artist query param', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([sampleListing]);

    await request(app).get('/listings?artist=GABC123');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { artist: 'GABC123' } })
    );
  });

  it('filters by owner query param', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?owner=GBOWNER');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { owner: 'GBOWNER' } })
    );
  });

  it('applies both artist and owner filters when both are provided', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?artist=GABC&owner=GBOWN');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { artist: 'GABC', owner: 'GBOWN' } })
    );
  });

  it('filters by category query param', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?category=Sculpture');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { category: 'Sculpture' } })
    );
  });

  it('returns empty array when no listings match', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);
    mockPrisma.listing.count.mockResolvedValue(0);

    const res = await request(app).get('/listings');
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ listings: [], total: 0 });
  });

  it('returns 500 when Prisma throws', async () => {
    mockPrisma.listing.findMany.mockRejectedValue(new Error('DB down'));

    const res = await request(app).get('/listings');
    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });

  it('caps offset at 10000', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?offset=50000');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ skip: 10000 })
    );
  });

  it('returns 400 for an invalid sort parameter', async () => {
    const res = await request(app).get('/listings?sort=bogus');

    expect(res.status).toBe(400);
    expect(res.body.error).toBeDefined();
    expect(mockPrisma.listing.findMany).not.toHaveBeenCalled();
  });

  it('returns 400 for a sort value colliding with an Object prototype property', async () => {
    const res = await request(app).get('/listings?sort=toString');

    expect(res.status).toBe(400);
    expect(res.body.error).toBeDefined();
    expect(mockPrisma.listing.findMany).not.toHaveBeenCalled();
  });

  it('orders by price ascending when sort=price_asc is provided', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?sort=price_asc');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ orderBy: { price: 'asc' } })
    );
  });

  it('orders by newest (createdAtLedger desc) when sort=newest is provided', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?sort=newest');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ orderBy: { createdAtLedger: 'desc' } })
    );
  });

  it('orders by oldest (createdAtLedger asc) when sort=oldest is provided', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    await request(app).get('/listings?sort=oldest');

    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ orderBy: { createdAtLedger: 'asc' } })
    );
  });
});

// ── GET /listings?search= ─────────────────────────────────────────────────────

describe('GET /listings?search=', () => {
  beforeEach(() => vi.clearAllMocks());

  it('matches artwork title, description and artist display name as well as addresses', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);
    mockPrisma.listing.count.mockResolvedValue(0);

    await request(app).get('/listings?search=Adire');

    const where = mockPrisma.listing.findMany.mock.calls[0][0].where;
    const fields = where.OR.map((c: object) => Object.keys(c)[0]);
    expect(fields).toEqual(['title', 'description', 'artistName', 'artist', 'collection']);
    expect(where.OR[0]).toEqual({ title: { contains: 'Adire', mode: 'insensitive' } });
  });
});

// ── GET /listings/:id ─────────────────────────────────────────────────────────

describe('GET /listings/:id', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns 400 for a malformed id instead of a 500', async () => {
    const res = await request(app).get('/listings/abc');

    expect(res.status).toBe(400);
    expect(mockPrisma.listing.findUnique).not.toHaveBeenCalled();
  });

  it('returns 404 when the listing is not indexed', async () => {
    mockPrisma.listing.findUnique.mockResolvedValue(null);

    const res = await request(app).get('/listings/99');

    expect(res.status).toBe(404);
  });

  it('returns the listing with resolved metadata', async () => {
    mockPrisma.listing.findUnique.mockResolvedValue({ ...sampleListing, metadataCid: 'QmCid' });
    mockResolveMetadataJson.mockResolvedValue({ title: 'Adire Dreams' });

    const res = await request(app).get('/listings/1');

    expect(res.status).toBe(200);
    expect(res.body.metadata).toEqual({ title: 'Adire Dreams' });
    expect(mockResolveMetadataJson).toHaveBeenCalledWith('QmCid');
  });

  it('returns metadata: null when the listing has no CID', async () => {
    mockPrisma.listing.findUnique.mockResolvedValue({ ...sampleListing, metadataCid: null });

    const res = await request(app).get('/listings/1');

    expect(res.status).toBe(200);
    expect(res.body.metadata).toBeNull();
    expect(mockResolveMetadataJson).not.toHaveBeenCalled();
  });
});

// ── GET /listings/:id/history ─────────────────────────────────────────────────

describe('GET /listings/:id/history', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns the event history for a listing', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([sampleEvent]);

    const res = await request(app).get('/listings/1/history');

    expect(res.status).toBe(200);
    expect(Array.isArray(res.body)).toBe(true);
    expect(res.body[0].eventType).toBe('LISTING_CREATED');
    // listingId BigInt serialised to string
    expect(res.body[0].listingId).toBe('1');
  });

  it('queries by the correct BigInt listingId', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);

    await request(app).get('/listings/42/history');

    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { listingId: BigInt('42') } })
    );
  });

  it('returns empty array when no events exist for the listing', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);

    const res = await request(app).get('/listings/99/history');
    expect(res.status).toBe(200);
    expect(res.body).toEqual([]);
  });

  it('returns 500 when Prisma throws', async () => {
    mockPrisma.marketplaceEvent.findMany.mockRejectedValue(new Error('DB down'));

    const res = await request(app).get('/listings/1/history');
    expect(res.status).toBe(500);
  });
});

// ── GET /activity/recent ──────────────────────────────────────────────────────

describe('GET /activity/recent', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns recent events', async () => {
    const events = Array.from({ length: 5 }, (_, i) => ({
      ...sampleEvent,
      id: i + 1,
      ledgerSequence: 100 + i,
    }));
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue(events);

    const res = await request(app).get('/activity/recent');

    expect(res.status).toBe(200);
    expect(res.body).toHaveLength(5);
  });

  it('requests at most 20 records ordered by ledger descending', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);

    await request(app).get('/activity/recent');

    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({
        take: 20,
        orderBy: { ledgerSequence: 'desc' },
      })
    );
  });

  it('returns 500 when Prisma throws', async () => {
    mockPrisma.marketplaceEvent.findMany.mockRejectedValue(new Error('DB error'));

    const res = await request(app).get('/activity/recent');
    expect(res.status).toBe(500);
  });
});

// ── GET /collections ─────────────────────────────────────────────────────────

describe('GET /collections', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns all collections', async () => {
    const sample = [{ contractAddress: 'CA', kind: 'normal_721', creator: 'GC', deployedAtLedger: 100 }];
    mockPrisma.collection.findMany.mockResolvedValue(sample);
    mockPrisma.collection.count.mockResolvedValue(1);

    const res = await request(app).get('/collections');
    expect(res.status).toBe(200);
    expect(Array.isArray(res.body.items)).toBe(true);
    expect(res.body.total).toBe(1);
  });

  it('filters by kind query param', async () => {
    mockPrisma.collection.findMany.mockResolvedValue([]);
    await request(app).get('/collections?kind=normal_721');
    expect(mockPrisma.collection.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { kind: 'normal_721' } })
    );
  });

  it('filters by creator query param', async () => {
    mockPrisma.collection.findMany.mockResolvedValue([]);
    await request(app).get('/collections?creator=GCREATOR');
    expect(mockPrisma.collection.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { creator: 'GCREATOR' } })
    );
  });

  it('returns 500 on db error', async () => {
    mockPrisma.collection.findMany.mockRejectedValue(new Error('DB down'));
    const res = await request(app).get('/collections');
    expect(res.status).toBe(500);
  });
});

// ── GET /creators/:address/collections ───────────────────────────────────────

describe('GET /creators/:address/collections', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns collections for a specific creator', async () => {
    const sample = [{ contractAddress: 'CA', kind: 'lazy_1155', creator: 'GCREATOR', deployedAtLedger: 200 }];
    mockPrisma.collection.findMany.mockResolvedValue(sample);
    mockPrisma.collection.count.mockResolvedValue(1);

    const res = await request(app).get('/creators/GCREATOR/collections');
    expect(res.status).toBe(200);
    expect(Array.isArray(res.body.items)).toBe(true);
    expect(res.body.total).toBe(1);
  });

  it('filters by creator address', async () => {
    mockPrisma.collection.findMany.mockResolvedValue([]);
    await request(app).get('/creators/OTHER/collections');
    expect(mockPrisma.collection.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ where: { creator: 'OTHER' } })
    );
  });
});

// ── GET /wallets/:address/activity ───────────────────────────────────────────

describe('GET /wallets/:address/activity', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns recent events for the wallet (actor or JSON field match)', async () => {
    const ev = {
      id: 3,
      listingId: '9',
      eventType: 'ARTWORK_SOLD',
      actor: 'GARTIST',
      data: { artist: 'GARTIST', buyer: 'GBUYER', price: '100' },
      ledgerSequence: 99,
      ledgerTimestamp: new Date('2024-01-15T00:00:00Z'),
    };
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([ev]);

    const res = await request(app).get('/wallets/GBUYER/activity?limit=10');

    expect(res.status).toBe(200);
    expect(Array.isArray(res.body)).toBe(true);
    expect(res.body[0].eventType).toBe('ARTWORK_SOLD');
    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({
        take: 10,
        orderBy: { ledgerSequence: 'desc' },
      })
    );
  });
});

// ── GET /wallets/:address/royalty-stats ──────────────────────────────────────

describe('GET /wallets/:address/royalty-stats', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns totals for resales where the wallet is in the recipients array', async () => {
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '20', payoutCount: 2n, listingIds: [1n, 2n] },
    ]);
    mockPrisma.marketplaceEvent.findFirst.mockResolvedValue({
      ledgerTimestamp: new Date(200000),
    });

    const res = await request(app).get('/wallets/GCREATOR/royalty-stats');

    expect(res.status).toBe(200);
    expect(res.body.payoutCount).toBe(2);
    expect(parseFloat(res.body.totalEarned)).toBeCloseTo(20, 4);
    expect(res.body.lastPayout).toBe(200000);
    expect(mockPrisma.$queryRaw).toHaveBeenCalledOnce();
    expect(mockPrisma.marketplaceEvent.findFirst).toHaveBeenCalledWith(
      expect.objectContaining({
        where: { eventType: 'ARTWORK_SOLD', listingId: { in: [1n, 2n] } },
      })
    );
  });
});

// ── GET /stats ───────────────────────────────────────────────────────────────

describe('GET /stats', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns overall stats successfully', async () => {
    mockPrisma.listing.count.mockImplementation(async (args?: any) => {
      if (args?.where?.status === 'Active') return 10;
      return 15; // total listings
    });
    mockPrisma.listing.aggregate.mockResolvedValue({
      _sum: { price: '5000.0000000' },
    });
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([
      { actor: 'ACTOR1' },
      { actor: 'ACTOR2' },
    ]);
    mockPrisma.marketplaceEvent.count.mockResolvedValue(5);
    mockPrisma.$queryRaw.mockResolvedValue([{ count: 2n }]);

    const res = await request(app).get('/stats');

    expect(res.status).toBe(200);
    expect(res.body.totalListings).toBe(15);
    expect(res.body.activeListings).toBe(10);
    expect(res.body.totalVolume).toBe('5000.0000000');
    expect(res.body.activeUsers).toBe(2); // unique actors
    expect(res.body.totalEvents).toBe(5);
  });

  it('returns stats with range query param', async () => {
    mockPrisma.listing.count.mockResolvedValue(15);
    mockPrisma.listing.aggregate.mockResolvedValue({ _sum: { price: '5000' } });
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([{ actor: 'A1' }]);
    mockPrisma.marketplaceEvent.count.mockResolvedValue(3);
    mockPrisma.$queryRaw.mockResolvedValue([{ count: 1n }]);

    const res = await request(app).get('/stats?range=week');

    expect(res.status).toBe(200);
    expect(res.body.timeRange).toBeDefined();
    expect(res.body.timeRange.from).toBeDefined();
    expect(res.body.timeRange.to).toBeDefined();
    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({
        where: expect.objectContaining({
          ledgerTimestamp: expect.any(Object),
        }),
      })
    );
  });

  it('returns 400 for invalid range', async () => {
    const res = await request(app).get('/stats?range=invalid');
    expect(res.status).toBe(400);
    expect(res.body.error).toBe('Invalid range value. Use day, week, or month.');
  });

  it('returns stats with from/to query params', async () => {
    mockPrisma.listing.count.mockResolvedValue(15);
    mockPrisma.listing.aggregate.mockResolvedValue({ _sum: { price: '5000' } });
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([{ actor: 'A1' }]);
    mockPrisma.marketplaceEvent.count.mockResolvedValue(3);
    mockPrisma.$queryRaw.mockResolvedValue([{ count: 1n }]);

    const res = await request(app).get('/stats?from=2024-01-01&to=2024-01-07');

    expect(res.status).toBe(200);
    expect(res.body.timeRange.from).toContain('2024-01-01');
    expect(res.body.timeRange.to).toContain('2024-01-07');
  });

  it('returns 400 for invalid date format', async () => {
    const res = await request(app).get('/stats?from=bad-date');
    expect(res.status).toBe(400);
    expect(res.body.error).toBe('Invalid from date format. Use ISO 8601.');
  });
});
// ── GET /wallets/:address/activity — extended coverage ───────────────────────

describe('GET /wallets/:address/activity — extended', () => {
  beforeEach(() => vi.clearAllMocks());

  it('defaults to limit 50 when no limit param is provided', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);
    await request(app).get('/wallets/GTEST/activity');
    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ take: 50 })
    );
  });

  it('caps limit at 200 when a higher value is requested', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);
    await request(app).get('/wallets/GTEST/activity?limit=500');
    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ take: 200 })
    );
  });

  it('returns an empty array when the wallet has no matching events', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);
    const res = await request(app).get('/wallets/GNOBODY/activity');
    expect(res.status).toBe(200);
    expect(res.body).toEqual([]);
  });

  it('returns 500 when the database throws', async () => {
    mockPrisma.marketplaceEvent.findMany.mockRejectedValue(new Error('DB error'));
    const res = await request(app).get('/wallets/GTEST/activity');
    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });

  it('queries both the actor field and JSON data fields including lending parties (#1481)', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);
    const addr = 'GACTORTEST';
    await request(app).get(`/wallets/${addr}/activity`);
    const call = mockPrisma.marketplaceEvent.findMany.mock.calls[0][0] as any;
    // Should contain an OR clause covering actor + multiple JSON paths
    expect(call.where.OR).toBeDefined();
    expect(call.where.OR.length).toBeGreaterThan(1);
    const hasActorClause = call.where.OR.some((c: any) => c.actor === addr);
    expect(hasActorClause).toBe(true);
    for (const key of ['lender', 'borrower', 'liquidator']) {
      expect(call.where.OR).toContainEqual({
        data: { path: [key], equals: addr },
      });
    }
  });

  it('orders results by ledgerSequence descending', async () => {
    mockPrisma.marketplaceEvent.findMany.mockResolvedValue([]);
    await request(app).get('/wallets/GTEST/activity');
    expect(mockPrisma.marketplaceEvent.findMany).toHaveBeenCalledWith(
      expect.objectContaining({ orderBy: { ledgerSequence: 'desc' } })
    );
  });
});

// ── GET /wallets/:address/royalty-stats — extended coverage ──────────────────

describe('GET /wallets/:address/royalty-stats — extended', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns zeros when the wallet has no secondary sales', async () => {
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '0', payoutCount: 0n, listingIds: [] },
    ]);
    const res = await request(app).get('/wallets/GNEW/royalty-stats');
    expect(res.status).toBe(200);
    expect(parseFloat(res.body.totalEarned)).toBe(0);
    expect(res.body.payoutCount).toBe(0);
    expect(res.body.lastPayout).toBe(0);
  });

  it('handles percentage of zero without producing NaN', async () => {
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '0', payoutCount: 1n, listingIds: [1n] },
    ]);
    const res = await request(app).get('/wallets/GCREATOR/royalty-stats');
    expect(res.status).toBe(200);
    expect(parseFloat(res.body.totalEarned)).toBe(0);
    expect(res.body.payoutCount).toBe(1);
  });

  it('returns 500 when the database throws', async () => {
    mockPrisma.$queryRaw.mockRejectedValue(new Error('DB error'));
    const res = await request(app).get('/wallets/GCREATOR/royalty-stats');
    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });

  it('picks the most recent sale event as lastPayout', async () => {
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '15', payoutCount: 3n, listingIds: [1n, 2n, 3n] },
    ]);
    mockPrisma.marketplaceEvent.findFirst.mockResolvedValue({
      ledgerTimestamp: new Date(200000),
    });
    const res = await request(app).get('/wallets/GCREATOR/royalty-stats');
    expect(res.status).toBe(200);
    expect(res.body.lastPayout).toBe(200 * 1000);
  });

  it('filters out self-sales in the royalty query', async () => {
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '0', payoutCount: 0n, listingIds: [] },
    ]);
    await request(app).get('/wallets/GCREATOR/royalty-stats');
    const [strings] = mockPrisma.$queryRaw.mock.calls[0] as unknown as [TemplateStringsArray, ...unknown[]];
    expect(strings.join(' ')).toContain('l.artist <>');
    expect(mockPrisma.$queryRaw).toHaveBeenCalledOnce();
  });

  it('accumulates totalEarned correctly across multiple resales', async () => {
    // 100 @ 1000 bps = 10; 200 @ 500 bps = 10; total = 20
    mockPrisma.$queryRaw.mockResolvedValue([
      { totalEarned: '20', payoutCount: 2n, listingIds: [1n, 2n] },
    ]);
    const res = await request(app).get('/wallets/GCREATOR/royalty-stats');
    expect(res.status).toBe(200);
    expect(parseFloat(res.body.totalEarned)).toBeCloseTo(20, 4);
    expect(res.body.payoutCount).toBe(2);
  });
});

// ── GET /wallets/:address/portfolio ──────────────────────────────────────────

describe('GET /wallets/:address/portfolio', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns total portfolio value based on collection floor prices', async () => {
    // Wallet owns NFTs in two collections
    mockPrisma.listing.findMany.mockResolvedValue([
      { collection: 'COLLECTION_A' },
      { collection: 'COLLECTION_A' },
      { collection: 'COLLECTION_B' },
    ]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([
      { collection: 'COLLECTION_B' },
    ]);

    // Floor prices: A=100 (2 owned), B=50 (2 owned)
    mockPrisma.listing.groupBy.mockResolvedValue([
      { collection: 'COLLECTION_A', _min: { price: '100.0000000' } },
      { collection: 'COLLECTION_B', _min: { price: '50.0000000' } },
    ]);

    const res = await request(app).get('/wallets/GWALLET/portfolio');

    expect(res.status).toBe(200);
    expect(res.body.totalValue).toBe('300.0000000');
    expect(res.body.collectionFloorPrices).toEqual({
      COLLECTION_A: '100.0000000',
      COLLECTION_B: '50.0000000',
    });
    expect(res.body.ownedCount).toBe(4); // 3 listings + 1 staked
  });

  it('returns zero when wallet owns no NFTs', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

    const res = await request(app).get('/wallets/GEMPTY/portfolio');

    expect(res.status).toBe(200);
    expect(res.body.totalValue).toBe('0.0000000');
    expect(res.body.collectionFloorPrices).toEqual({});
    expect(res.body.ownedCount).toBe(0);
  });

  it('excludes collections with no active floor price', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([
      { collection: 'COLLECTION_X' },
    ]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

    // No Active listing exists for this collection
    mockPrisma.listing.groupBy.mockResolvedValue([
      { collection: 'COLLECTION_X', _min: { price: null } },
    ]);

    const res = await request(app).get('/wallets/GWALLET/portfolio');

    expect(res.status).toBe(200);
    expect(res.body.totalValue).toBe('0.0000000');
    expect(res.body.collectionFloorPrices).toEqual({});
  });

  it('returns 500 when Prisma throws', async () => {
    mockPrisma.listing.findMany.mockRejectedValue(new Error('DB down'));

    const res = await request(app).get('/wallets/GWALLET/portfolio');
    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });

  it('sums floor prices from multiple collections correctly', async () => {
    // 3 collections: floor prices 10, 200, 3000
    mockPrisma.listing.findMany.mockResolvedValue([
      { collection: 'C1' },
      { collection: 'C2' },
      { collection: 'C3' },
    ]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([]);

    mockPrisma.listing.groupBy.mockResolvedValue([
      { collection: 'C1', _min: { price: '10.0000000' } },
      { collection: 'C2', _min: { price: '200.0000000' } },
      { collection: 'C3', _min: { price: '3000.0000000' } },
    ]);

    const res = await request(app).get('/wallets/GWALLET/portfolio');

    expect(res.status).toBe(200);
    expect(res.body.totalValue).toBe('3210.0000000');
    expect(res.body.ownedCount).toBe(3);
  });

  it('deduplicates collections when wallet has both owned and staked NFTs in same collection', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([
      { collection: 'COLLECTION_C' },
    ]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([
      { collection: 'COLLECTION_C' },
    ]);

    mockPrisma.listing.groupBy.mockResolvedValue([
      { collection: 'COLLECTION_C', _min: { price: '75.5000000' } },
    ]);

    const res = await request(app).get('/wallets/GWALLET/portfolio');

    expect(res.status).toBe(200);
    // Floor price applies to each owned NFT in the collection
    expect(res.body.totalValue).toBe('151.0000000');
    expect(res.body.ownedCount).toBe(2);
    expect(mockPrisma.listing.groupBy).toHaveBeenCalledTimes(1);
  });
});

describe('GET /wallets/:address/tokens', () => {
  beforeEach(() => vi.clearAllMocks());

  it('resolves artwork metadata for staked tokens from their indexed listing', async () => {
    const tokenAddress = 'C_COLLECTION';
    const listing = {
      collection: tokenAddress,
      nftTokenId: 7n,
      metadataCid: 'artwork-cid',
      title: 'Indexed title',
      updatedAtLedger: 10,
    };
    mockPrisma.listing.findMany
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([listing]);
    mockPrisma.stakedNFT.findMany.mockResolvedValue([
      {
        owner: WALLET,
        tokenAddress,
        collection: tokenAddress,
        tokenId: 7n,
        stakedAt: new Date('2026-01-01T00:00:00.000Z'),
        status: 'Active',
        rewardsEarned: '0',
      },
    ]);
    mockResolveMetadataJson.mockResolvedValue({
      title: 'Staked artwork',
      image: 'ipfs://artwork-image-cid',
    });

    const res = await request(app).get(`/wallets/${WALLET}/tokens`);

    expect(res.status).toBe(200);
    expect(res.body.stakedNFTs[0]).toEqual(
      expect.objectContaining({
        collection: tokenAddress,
        tokenId: '7',
        name: 'Staked artwork',
        image: 'ipfs://artwork-image-cid',
      }),
    );
    expect(mockResolveMetadataJson).toHaveBeenCalledWith('artwork-cid');
  });
});

// ── PUT /wallets/:address/preferences (POST /settings) ───────────────────────

describe('PUT /wallets/:address/preferences', () => {
  beforeEach(async () => {
    vi.clearAllMocks();
    await strictRateLimiter.resetKey('127.0.0.1');
  });

  it('creates a new preferences record via upsert when none exists', async () => {
    const savedPrefs = {
      walletAddress: WALLET,
      theme: 'light',
      currency: 'USDC',
      priceAlerts: true,
    };
    mockPrisma.userPreferences.upsert.mockResolvedValue(savedPrefs);
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'light', currency: 'USDC', priceAlerts: true });

    expect(res.status).toBe(200);
    expect(res.body).toEqual(savedPrefs);
    expect(mockPrisma.userPreferences.upsert).toHaveBeenCalledWith(
      expect.objectContaining({
        where: { walletAddress: WALLET },
        create: expect.objectContaining({
          walletAddress: WALLET,
          theme: 'light',
          currency: 'USDC',
          priceAlerts: true,
        }),
      })
    );
  });

  it('persists theme/currency/priceAlerts/offerUpdates/auctionEndings/language fields (#1474)', async () => {
    mockPrisma.userPreferences.upsert.mockResolvedValue({});
    const auth = signChallenge();

    await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({
        theme: 'dark',
        currency: 'NGN',
        priceAlerts: true,
        offerUpdates: false,
        auctionEndings: false,
        language: 'fr',
      });

    const args = mockPrisma.userPreferences.upsert.mock.calls[0][0];
    const expected = {
      theme: 'dark',
      currency: 'NGN',
      priceAlerts: true,
      offerUpdates: false,
      auctionEndings: false,
      language: 'fr',
    };
    expect(args.update).toEqual(expected);
    expect(args.create).toEqual({ walletAddress: WALLET, ...expected });
  });

  it('defaults offerUpdates and auctionEndings to true on create when omitted (#1474)', async () => {
    mockPrisma.userPreferences.upsert.mockResolvedValue({});
    const auth = signChallenge();

    await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'light' });

    const args = mockPrisma.userPreferences.upsert.mock.calls[0][0];
    expect(args.create).toEqual({
      walletAddress: WALLET,
      theme: 'light',
      currency: 'XLM',
      priceAlerts: false,
      offerUpdates: true,
      auctionEndings: true,
      language: 'en',
    });
    expect(args.update).toEqual({ theme: 'light' });
  });

  it('rejects unknown fields with 400 field errors', async () => {
    const auth = signChallenge();
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'dark', unknownField: true });

    expect(res.status).toBe(400);
    expect(res.body.fields).toBeDefined();
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('rejects non-boolean offerUpdates and auctionEndings values (#1474)', async () => {
    const auth = signChallenge();
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ offerUpdates: 'false', auctionEndings: 1 });

    expect(res.status).toBe(400);
    expect(res.body.fields?.offerUpdates).toBeDefined();
    expect(res.body.fields?.auctionEndings).toBeDefined();
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('rejects non-boolean priceAlerts strings', async () => {
    const auth = signChallenge();
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ priceAlerts: 'false' });

    expect(res.status).toBe(400);
    expect(res.body.fields?.priceAlerts).toBeDefined();
  });

  it('rejects invalid preference field types and overlong language values', async () => {
    const auth = signChallenge();
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 1, currency: 123, language: 'x'.repeat(17) });

    expect(res.status).toBe(400);
    expect(res.body.fields).toEqual(
      expect.objectContaining({
        theme: expect.any(String),
        currency: expect.any(String),
        language: expect.any(String),
      }),
    );
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('rejects invalid currency and theme values', async () => {
    const auth = signChallenge();
    const badCurrency = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ currency: 'BTC' });
    expect(badCurrency.status).toBe(400);
    expect(badCurrency.body.fields?.currency).toBeDefined();

    const auth2 = signChallenge();
    const badTheme = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth2.challenge)
      .set('x-wallet-signature', auth2.signature)
      .send({ theme: 'neon' });
    expect(badTheme.status).toBe(400);
    expect(badTheme.body.fields?.theme).toBeDefined();
  });

  it('requires a signed challenge (401 when missing)', async () => {
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .send({ theme: 'dark' });
    expect(res.status).toBe(401);
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('rejects signed challenges without a timestamp or with an expired timestamp', async () => {
    const missingTimestamp = signChallenge(WALLET, walletKp, null);
    const missingTimestampRes = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', missingTimestamp.challenge)
      .set('x-wallet-signature', missingTimestamp.signature)
      .send({ theme: 'dark' });
    expect(missingTimestampRes.status).toBe(401);

    const expiredTimestamp = signChallenge(WALLET, walletKp, Date.now() - 6 * 60 * 1000);
    const expiredTimestampRes = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', expiredTimestamp.challenge)
      .set('x-wallet-signature', expiredTimestamp.signature)
      .send({ theme: 'dark' });
    expect(expiredTimestampRes.status).toBe(401);
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('returns 401 when signature does not match the path address', async () => {
    const other = Keypair.random();
    const auth = signChallenge(WALLET, other);
    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'dark' });
    expect(res.status).toBe(401);
    expect(mockPrisma.userPreferences.upsert).not.toHaveBeenCalled();
  });

  it('rejects invalid Stellar public keys', async () => {
    const auth = signChallenge();
    const res = await request(app)
      .put('/wallets/GWALLET/preferences')
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'dark' });
    expect(res.status).toBe(400);
    expect(res.body.error).toMatch(/Invalid Stellar public key/i);
  });

  it('updates an existing preferences record via upsert', async () => {
    const updatedPrefs = {
      walletAddress: WALLET,
      theme: 'dark',
      currency: 'XLM',
      priceAlerts: false,
    };
    mockPrisma.userPreferences.upsert.mockResolvedValue(updatedPrefs);
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'dark', currency: 'XLM', priceAlerts: false });

    expect(res.status).toBe(200);
    expect(res.body).toEqual(updatedPrefs);
    expect(mockPrisma.userPreferences.upsert).toHaveBeenCalledWith(
      expect.objectContaining({
        where: { walletAddress: WALLET },
        update: expect.objectContaining({
          theme: 'dark',
          currency: 'XLM',
          priceAlerts: false,
        }),
      })
    );
  });

  it('handles partial updates with only theme provided', async () => {
    mockPrisma.userPreferences.upsert.mockResolvedValue({
      walletAddress: WALLET,
      theme: 'light',
      currency: 'XLM',
      priceAlerts: false,
    });
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'light' });

    expect(res.status).toBe(200);
    expect(mockPrisma.userPreferences.upsert).toHaveBeenCalledWith(
      expect.objectContaining({
        update: expect.objectContaining({ theme: 'light' }),
      })
    );
  });

  it('uses defaults for create when fields are omitted', async () => {
    mockPrisma.userPreferences.upsert.mockResolvedValue({
      walletAddress: WALLET,
      theme: 'dark',
      currency: 'XLM',
      priceAlerts: false,
    });
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({});

    expect(res.status).toBe(200);
    expect(mockPrisma.userPreferences.upsert).toHaveBeenCalledWith(
      expect.objectContaining({
        create: expect.objectContaining({
          walletAddress: WALLET,
          theme: 'dark',
          currency: 'XLM',
          priceAlerts: false,
        }),
      })
    );
  });

  it('returns 500 when Prisma throws during upsert', async () => {
    mockPrisma.userPreferences.upsert.mockRejectedValue(new Error('DB down'));
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({ theme: 'dark' });

    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });

  it('passes undefined update fields when body is empty so Prisma ignores them', async () => {
    mockPrisma.userPreferences.upsert.mockResolvedValue({
      walletAddress: WALLET,
      theme: 'dark',
      currency: 'XLM',
      priceAlerts: false,
    });
    const auth = signChallenge();

    const res = await request(app)
      .put(`/wallets/${WALLET}/preferences`)
      .set('x-wallet-challenge', auth.challenge)
      .set('x-wallet-signature', auth.signature)
      .send({});

    expect(res.status).toBe(200);
    const call = mockPrisma.userPreferences.upsert.mock.calls[0][0] as any;
    // update should not contain undefined values leaking through
    expect(call.update.theme).toBeUndefined();
    expect(call.update.currency).toBeUndefined();
    expect(call.update.priceAlerts).toBeUndefined();
  });
});

// ── GET /collections/:id/stats ───────────────────────────────────────────────

describe('GET /collections/:id/stats', () => {
  const CONTRACT = 'CCONTRACT123';

  beforeEach(() => vi.clearAllMocks());

  it('correctly aggregates volume, floor price, and total items', async () => {
    mockPrisma.collection.findUnique.mockResolvedValue({
      contractAddress: CONTRACT,
      kind: 'normal_721',
      creator: 'GCREATOR',
      deployedAtLedger: 100,
    });
    mockPrisma.listing.aggregate
      .mockResolvedValueOnce({ _sum: { price: '3000.0000000' } })  // volume
      .mockResolvedValueOnce({ _min: { price: '500.0000000' } });  // floor
    mockPrisma.listing.count.mockResolvedValue(12);

    const res = await request(app).get(`/collections/${CONTRACT}/stats`);

    expect(res.status).toBe(200);
    expect(res.body.contractAddress).toBe(CONTRACT);
    expect(res.body.totalVolume).toBe('3000.0000000');
    expect(res.body.floorPrice).toBe('500.0000000');
    expect(res.body.totalItems).toBe(12);
  });

  it('returns null floorPrice when there are no active listings', async () => {
    mockPrisma.collection.findUnique.mockResolvedValue({ contractAddress: CONTRACT });
    mockPrisma.listing.aggregate
      .mockResolvedValueOnce({ _sum: { price: null } })
      .mockResolvedValueOnce({ _min: { price: null } });
    mockPrisma.listing.count.mockResolvedValue(0);

    const res = await request(app).get(`/collections/${CONTRACT}/stats`);

    expect(res.status).toBe(200);
    expect(res.body.totalVolume).toBe('0');
    expect(res.body.floorPrice).toBeNull();
    expect(res.body.totalItems).toBe(0);
  });

  it('returns 404 when the collection does not exist', async () => {
    mockPrisma.collection.findUnique.mockResolvedValue(null);

    const res = await request(app).get('/collections/DOESNOTEXIST/stats');

    expect(res.status).toBe(404);
    expect(res.body.error).toBe('Collection not found');
  });

  it('returns 500 when the database throws', async () => {
    mockPrisma.collection.findUnique.mockRejectedValue(new Error('DB down'));

    const res = await request(app).get(`/collections/${CONTRACT}/stats`);

    expect(res.status).toBe(500);
    expect(res.body.error).toBeDefined();
  });
});

// ── SSE wallet filtering (issue #468) ─────────────────────────────────────────

describe('eventMatchesWallet', () => {
  const wallet = 'GWALLET';

  it('matches when actor equals the wallet', () => {
    expect(eventMatchesWallet({ actor: wallet, data: {} }, wallet)).toBe(true);
  });

  it('matches when top-level recipient equals the wallet', () => {
    expect(
      eventMatchesWallet({ actor: 'GOTHER', recipient: wallet, data: {} }, wallet)
    ).toBe(true);
  });

  it('matches buyer / artist / offerer / lender / borrower / liquidator fields in data (#1481)', () => {
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { buyer: wallet } }, wallet)
    ).toBe(true);
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { artist: wallet } }, wallet)
    ).toBe(true);
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { offerer: wallet } }, wallet)
    ).toBe(true);
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { lender: wallet } }, wallet)
    ).toBe(true);
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { borrower: wallet } }, wallet)
    ).toBe(true);
    expect(
      eventMatchesWallet({ actor: 'GOTHER', data: { liquidator: wallet } }, wallet)
    ).toBe(true);
  });

  it('matches royalty recipients array', () => {
    expect(
      eventMatchesWallet(
        {
          actor: 'GOTHER',
          data: { recipients: [{ address: wallet, percentage: 500 }] },
        },
        wallet
      )
    ).toBe(true);
  });

  it('returns false for unrelated events', () => {
    expect(
      eventMatchesWallet(
        { actor: 'GOTHER', data: { buyer: 'GBUYER', artist: 'GARTIST' } },
        wallet
      )
    ).toBe(false);
  });
});

// ── GET /wallets/:address/preferences (issue #580) ──────────────────────────

describe('GET /wallets/:address/preferences', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns user preferences when they exist', async () => {
    const prefs = {
      walletAddress: 'GUSER123',
      theme: 'dark',
      currency: 'XLM',
      priceAlerts: true,
      updatedAt: new Date('2024-01-01T00:00:00Z'),
    };
    mockPrisma.userPreferences.findUnique.mockResolvedValue(prefs);

    const res = await request(app).get('/wallets/GUSER123/preferences');

    expect(res.status).toBe(200);
    expect(res.body.walletAddress).toBe('GUSER123');
    expect(res.body.theme).toBe('dark');
    expect(res.body.currency).toBe('XLM');
    expect(res.body.priceAlerts).toBe(true);
  });

  it('returns empty object (falls back to defaults) when no preferences exist', async () => {
    mockPrisma.userPreferences.findUnique.mockResolvedValue(null);

    const res = await request(app).get('/wallets/GNEWUSER/preferences');

    expect(res.status).toBe(200);
    expect(res.body).toEqual({});
  });

  it('queries by correct wallet address', async () => {
    mockPrisma.userPreferences.findUnique.mockResolvedValue(null);

    await request(app).get('/wallets/GSPECIFIC/preferences');

    expect(mockPrisma.userPreferences.findUnique).toHaveBeenCalledWith(
      expect.objectContaining({ where: { walletAddress: 'GSPECIFIC' } })
    );
  });

  it('returns 500 when database throws', async () => {
    mockPrisma.userPreferences.findUnique.mockRejectedValue(new Error('DB down'));

    const res = await request(app).get('/wallets/GUSER/preferences');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch preferences');
  });

  it('allows frontend to implement default preferences locally', async () => {
    mockPrisma.userPreferences.findUnique.mockResolvedValue(null);

    const res = await request(app).get('/wallets/GNEW/preferences');

    expect(res.status).toBe(200);
    // Empty object signals no preferences; client applies defaults (dark, XLM, false)
    expect(Object.keys(res.body).length).toBe(0);
  });
});

// ── SSE /wallets/:address/events (issue #581, #582) ─────────────────────────

describe('SSE /wallets/:address/events', () => {
  beforeEach(() => vi.clearAllMocks());

  it('accepts SSE connections for wallet-specific events', () => new Promise<void>((resolve, reject) => {
    const req = request(app).get('/wallets/GWALLET123/events');
    req.buffer(false);
    req.on('response', (res) => {
      try {
        res.on('error', () => {});
        expect(res.status).toBe(200);
        expect(res.headers['content-type']).toContain('text/event-stream');
        expect(res.headers['cache-control']).toBe('no-cache');
        expect(res.headers['connection']).toBe('keep-alive');
        req.abort();
        resolve();
      } catch (err) {
        req.abort();
        reject(err);
      }
    });
    req.on('error', (err) => {
      if (err.message === 'aborted') return;
      reject(err);
    });
    req.end();
  }));

  it('sets correct SSE headers for event streaming', () => new Promise<void>((resolve, reject) => {
    const req = request(app).get('/wallets/GWALLET/events');
    req.buffer(false);
    req.on('response', (res) => {
      try {
        res.on('error', () => {});
        expect(res.headers['content-type']).toContain('text/event-stream');
        expect(res.headers['cache-control']).toBe('no-cache');
        expect(res.headers['connection']).toBe('keep-alive');
        req.abort();
        resolve();
      } catch (err) {
        req.abort();
        reject(err);
      }
    });
    req.on('error', (err) => {
      if (err.message === 'aborted') return;
      reject(err);
    });
    req.end();
  }));

  it('returns 200 for SSE connection', () => new Promise<void>((resolve, reject) => {
    const req = request(app).get('/wallets/GWALLET/events');
    req.buffer(false);
    req.on('response', (res) => {
      try {
        res.on('error', () => {});
        expect(res.status).toBe(200);
        req.abort();
        resolve();
      } catch (err) {
        req.abort();
        reject(err);
      }
    });
    req.on('error', (err) => {
      if (err.message === 'aborted') return;
      reject(err);
    });
    req.end();
  }));

  it('only broadcasts events matching the wallet address', () => new Promise<void>((resolve, reject) => {
    // Verify filtering logic at endpoint level
    const req = request(app).get('/wallets/GSPECIFIC/events');
    req.buffer(false);
    req.on('response', (res) => {
      try {
        res.on('error', () => {});
        expect(res.status).toBe(200);
        // Actual event filtering happens in eventMatchesWallet which is tested separately
        req.abort();
        resolve();
      } catch (err) {
        req.abort();
        reject(err);
      }
    });
    req.on('error', (err) => {
      if (err.message === 'aborted') return;
      reject(err);
    });
    req.end();
  }));
});

// ── Extended SSE event filtering tests (issue #581) ──────────────────────────

describe('SSE event filtering for wallet-specific broadcasts', () => {
  const wallet = 'GBROADCAST';

  it('broadcasts events where wallet is the actor', () => {
    const event = {
      id: 1,
      actor: wallet,
      data: { price: '100' },
      ledgerSequence: 50,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('broadcasts events where wallet is the buyer', () => {
    const event = {
      id: 2,
      actor: 'GOTHER',
      data: { buyer: wallet, price: '200' },
      ledgerSequence: 51,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('broadcasts events where wallet is listed as recipient', () => {
    const event = {
      id: 3,
      actor: 'GARTIST',
      data: { recipients: [{ address: wallet, percentage: 1000 }] },
      ledgerSequence: 52,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('does not broadcast events unrelated to wallet', () => {
    const event = {
      id: 4,
      actor: 'GOTHER1',
      data: { buyer: 'GOTHER2', artist: 'GOTHER3' },
      ledgerSequence: 53,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(false);
  });

  it('broadcasts events where wallet is the artist', () => {
    const event = {
      id: 5,
      actor: 'GBUYER',
      data: { artist: wallet, price: '500' },
      ledgerSequence: 54,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('broadcasts events where wallet is the offerer', () => {
    const event = {
      id: 6,
      actor: 'GOTHER',
      data: { offerer: wallet, amount: '1000' },
      ledgerSequence: 55,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('handles recipients as array of objects correctly', () => {
    const event = {
      id: 7,
      actor: 'GSELLER',
      data: {
        recipients: [
          { address: 'GOTHER', percentage: 500 },
          { address: wallet, percentage: 500 },
        ],
      },
      ledgerSequence: 56,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('handles recipients as array of strings correctly', () => {
    const event = {
      id: 8,
      actor: 'GSELLER',
      data: { recipients: [wallet, 'GOTHER'] },
      ledgerSequence: 57,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(true);
  });

  it('filters out events with null data gracefully', () => {
    const event = {
      id: 9,
      actor: 'GOTHER',
      data: null,
      ledgerSequence: 58,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(false);
  });

  it('filters out events with undefined data gracefully', () => {
    const event = {
      id: 10,
      actor: 'GOTHER',
      data: undefined,
      ledgerSequence: 59,
    };
    expect(eventMatchesWallet(event, wallet)).toBe(false);
  });
});

// ── Lending API: Transaction & Error Handling Tests (Issue #1161) ───────────────

describe('GET /lending/listings — transactional consistency', () => {
  beforeEach(() => vi.clearAllMocks());

  it('executes findMany and count within a single $transaction', async () => {
    const transactionSpy = vi.spyOn(mockPrisma, '$transaction');
    mockPrisma.lendingListing.findMany.mockResolvedValue([
      { listingId: 1n, nftContract: 'CNFT', currency: 'XLM', status: 'Open' },
    ]);
    mockPrisma.lendingListing.count.mockResolvedValue(1);

    const res = await request(app).get('/lending/listings?limit=10&offset=0');

    expect(res.status).toBe(200);
    expect(transactionSpy).toHaveBeenCalled();
    const txArg = transactionSpy.mock.calls[0][0];
    expect(Array.isArray(txArg)).toBe(true);
    expect(txArg).toHaveLength(2);
    // Verify both operations were passed to the transaction
    expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { status: 'Open' },
      take: 10,
    }));
    expect(mockPrisma.lendingListing.count).toHaveBeenCalledWith(expect.objectContaining({
      where: { status: 'Open' },
    }));
  });

  it('returns 500 when findMany fails inside transaction', async () => {
    mockPrisma.lendingListing.findMany.mockRejectedValue(new Error('DB connection lost'));

    const res = await request(app).get('/lending/listings');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending listings');
  });

  it('returns 500 when count fails inside transaction', async () => {
    mockPrisma.lendingListing.findMany.mockResolvedValue([]);
    mockPrisma.lendingListing.count.mockRejectedValue(new Error('Count query failed'));

    const res = await request(app).get('/lending/listings');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending listings');
  });

  it('filters by collection and ignores unsupported currency query param', async () => {
    mockPrisma.lendingListing.findMany.mockResolvedValue([]);
    mockPrisma.lendingListing.count.mockResolvedValue(0);

    await request(app).get('/lending/listings?collection=CNFT123&currency=USDC');

    expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { status: 'Open', nftContract: 'CNFT123' },
    }));
    expect(mockPrisma.lendingListing.count).toHaveBeenCalledWith(expect.objectContaining({
      where: { status: 'Open', nftContract: 'CNFT123' },
    }));
  });
});

describe('GET /lending/stats — transactional consistency', () => {
  beforeEach(() => vi.clearAllMocks());

  it('executes TVL aggregate, activeLoans count, and volume aggregate within a single $transaction', async () => {
    const transactionSpy = vi.spyOn(mockPrisma, '$transaction');
    mockPrisma.lendingPosition.aggregate
      .mockResolvedValueOnce({ _sum: { collateralAmount: '1000000' } }) // TVL
      .mockResolvedValueOnce({ _sum: { collateralAmount: '5000000' } }); // totalVolume
    mockPrisma.lendingPosition.count.mockResolvedValue(5);

    const res = await request(app).get('/lending/stats');

    expect(res.status).toBe(200);
    expect(transactionSpy).toHaveBeenCalled();
    const txArg = transactionSpy.mock.calls[0][0];
    expect(Array.isArray(txArg)).toBe(true);
    expect(txArg).toHaveLength(3);
    expect(res.body).toEqual({ tvl: '1000000', activeLoans: 5, totalVolume: '5000000' });
  });

  it('returns 500 when TVL aggregate fails inside transaction', async () => {
    mockPrisma.lendingPosition.aggregate.mockRejectedValueOnce(new Error('Aggregate failed'));
    mockPrisma.lendingPosition.aggregate.mockResolvedValueOnce({ _sum: { collateralAmount: '5000000' } });
    mockPrisma.lendingPosition.count.mockResolvedValue(5);

    const res = await request(app).get('/lending/stats');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending stats');
  });

  it('returns 500 when activeLoans count fails inside transaction', async () => {
    mockPrisma.lendingPosition.aggregate
      .mockResolvedValueOnce({ _sum: { collateralAmount: '1000000' } })
      .mockResolvedValueOnce({ _sum: { collateralAmount: '5000000' } });
    mockPrisma.lendingPosition.count.mockRejectedValueOnce(new Error('Count failed'));

    const res = await request(app).get('/lending/stats');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending stats');
  });

  it('returns 500 when volume aggregate fails inside transaction', async () => {
    mockPrisma.lendingPosition.aggregate
      .mockResolvedValueOnce({ _sum: { collateralAmount: '1000000' } });
    mockPrisma.lendingPosition.aggregate.mockRejectedValueOnce(new Error('Volume failed'));
    mockPrisma.lendingPosition.count.mockResolvedValue(5);

    const res = await request(app).get('/lending/stats');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending stats');
  });
});

describe('GET /lending/loans/:lender — transactional consistency', () => {
  beforeEach(() => vi.clearAllMocks());

  it('executes listings and positions findMany within a single $transaction', async () => {
    const transactionSpy = vi.spyOn(mockPrisma, '$transaction');
    mockPrisma.lendingListing.findMany.mockResolvedValue([
      { listingId: 1n, lender: 'GLENDER', status: 'Open' },
    ]);
    mockPrisma.lendingPosition.findMany.mockResolvedValue([
      { positionId: 1n, lender: 'GLENDER', listingId: 1n, status: 'Active' },
    ]);

    const res = await request(app).get('/lending/loans/GLENDER?limit=10&offset=0');

    expect(res.status).toBe(200);
    expect(transactionSpy).toHaveBeenCalled();
    const txArg = transactionSpy.mock.calls[0][0];
    expect(Array.isArray(txArg)).toBe(true);
    expect(txArg).toHaveLength(2);
    expect(mockPrisma.lendingListing.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { lender: 'GLENDER' },
      take: 10,
    }));
    expect(mockPrisma.lendingPosition.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { lender: 'GLENDER' },
      take: 10,
    }));
  });

  it('returns 500 when listings query fails inside transaction', async () => {
    mockPrisma.lendingListing.findMany.mockRejectedValue(new Error('Listings query failed'));

    const res = await request(app).get('/lending/loans/GLENDER');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch loans');
  });

  it('returns 500 when positions query fails inside transaction', async () => {
    mockPrisma.lendingListing.findMany.mockResolvedValue([]);
    mockPrisma.lendingPosition.findMany.mockRejectedValue(new Error('Positions query failed'));

    const res = await request(app).get('/lending/loans/GLENDER');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch loans');
  });
});

describe('GET /lending/positions/:borrower — transactional consistency', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns positions and handles query parameters', async () => {
    mockPrisma.lendingPosition.findMany.mockResolvedValue([
      { positionId: 1n, borrower: 'GBORROWER', listingId: 1n, status: 'Active' },
    ]);
    mockPrisma.lendingListing.findMany.mockResolvedValue([
      { listingId: 1n, nftContract: 'CNFT', status: 'Open' },
    ]);

    const res = await request(app).get('/lending/positions/GBORROWER');

    expect(res.status).toBe(200);
    expect(mockPrisma.lendingPosition.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { borrower: 'GBORROWER' },
    }));
  });

  it('returns 500 when positions query fails', async () => {
    mockPrisma.lendingPosition.findMany.mockRejectedValue(new Error('Positions query failed'));

    const res = await request(app).get('/lending/positions/GBORROWER');

    expect(res.status).toBe(500);
    expect(res.body.error).toBe('Failed to fetch lending positions');
  });
});

describe('GET /offers', () => {
  beforeEach(() => vi.clearAllMocks());

  it('filters by offerer and status with pagination and enriches with listing summary', async () => {
    const sampleOffer = {
      offerId: 10n,
      listingId: 1n,
      offerer: 'GOFFERER',
      amount: '5000000.0000000',
      token: 'CTOKEN',
      status: 'Pending',
      createdAtLedger: 100,
      updatedAtLedger: 105,
    };
    mockPrisma.offer.findMany.mockResolvedValue([sampleOffer]);
    mockPrisma.offer.count.mockResolvedValue(1);
    mockPrisma.listing.findMany.mockResolvedValue([sampleListing]);

    const res = await request(app).get('/offers?offerer=GOFFERER&status=Pending&limit=10&offset=5');

    expect(res.status).toBe(200);
    expect(res.body.total).toBe(1);
    expect(res.body.items).toHaveLength(1);
    expect(res.body.items[0].offerId).toBe('10');
    expect(res.body.items[0].listing.listing_id).toBe('1');
    expect(mockPrisma.offer.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { offerer: 'GOFFERER', status: 'Pending' },
      take: 10,
      skip: 5,
    }));
  });

  it('filters by owner via Listing join and returns offers with listing summary', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([sampleListing]);
    mockPrisma.offer.findMany.mockResolvedValue([
      {
        offerId: 11n,
        listingId: 1n,
        offerer: 'GBUYER',
        amount: '8000000.0000000',
        token: 'CTOKEN',
        status: 'Pending',
        createdAtLedger: 110,
        updatedAtLedger: 110,
      },
    ]);
    mockPrisma.offer.count.mockResolvedValue(1);

    const res = await request(app).get('/offers?owner=GABC123');

    expect(res.status).toBe(200);
    expect(res.body.total).toBe(1);
    expect(res.body.items[0].listing.artist).toBe('GABC123');
    expect(mockPrisma.listing.findMany).toHaveBeenCalledWith({
      where: {
        OR: [{ owner: 'GABC123' }, { owner: null, artist: 'GABC123' }],
      },
    });
    expect(mockPrisma.offer.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { listingId: { in: [1n] } },
    }));
  });

  it('returns empty offers and total 0 when owner has no listings', async () => {
    mockPrisma.listing.findMany.mockResolvedValue([]);

    const res = await request(app).get('/offers?owner=GNONE');

    expect(res.status).toBe(200);
    expect(res.body).toEqual({ items: [], total: 0 });
    expect(mockPrisma.offer.findMany).not.toHaveBeenCalled();
  });

  it('returns 400 for invalid listing_id format', async () => {
    const res = await request(app).get('/offers?listing_id=abc');

    expect(res.status).toBe(400);
    expect(res.body.error).toBe('Invalid listing_id format');
  });

  it('sets X-Total-Count header on /offers response', async () => {
    mockPrisma.offer.findMany.mockResolvedValue([]);
    mockPrisma.offer.count.mockResolvedValue(42);

    const res = await request(app).get('/offers?offerer=GOFFERER');

    expect(res.status).toBe(200);
    expect(res.headers['x-total-count']).toBe('42');
    expect(res.body).toEqual({ items: [], total: 42 });
  });
});

describe('GET /auctions — pagination', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns { items, total } with default limit=100, offset=0, and X-Total-Count', async () => {
    mockPrisma.auction.findMany.mockResolvedValue([]);
    mockPrisma.auction.count.mockResolvedValue(5);

    const res = await request(app).get('/auctions');

    expect(res.status).toBe(200);
    expect(res.headers['x-total-count']).toBe('5');
    expect(res.body).toEqual({ items: [], total: 5 });
    expect(mockPrisma.auction.findMany).toHaveBeenCalledWith(expect.objectContaining({
      take: 100,
      skip: 0,
    }));
  });

  it('clamps limit to 500 and applies offset', async () => {
    mockPrisma.auction.findMany.mockResolvedValue([]);
    mockPrisma.auction.count.mockResolvedValue(0);

    const res = await request(app).get('/auctions?limit=9999&offset=200');

    expect(res.status).toBe(200);
    expect(mockPrisma.auction.findMany).toHaveBeenCalledWith(expect.objectContaining({
      take: 500,
      skip: 200,
    }));
  });
});

describe('GET /wallets/:address/staked — pagination', () => {
  beforeEach(() => vi.clearAllMocks());

  it('returns { items, total } with default pagination and X-Total-Count', async () => {
    mockPrisma.stakedNFT.findMany.mockResolvedValue([]);
    mockPrisma.stakedNFT.count.mockResolvedValue(3);

    const res = await request(app).get('/wallets/GWALLET/staked?limit=25&offset=50');

    expect(res.status).toBe(200);
    expect(res.headers['x-total-count']).toBe('3');
    expect(res.body).toEqual({ items: [], total: 3 });
    expect(mockPrisma.stakedNFT.findMany).toHaveBeenCalledWith(expect.objectContaining({
      where: { owner: 'GWALLET', status: 'Active' },
      take: 25,
      skip: 50,
    }));
  });
});

