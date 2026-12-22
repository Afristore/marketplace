import {
  rpc,
  Contract,
  TransactionBuilder,
  BASE_FEE,
  nativeToScVal,
  scValToNative,
  Keypair,
  Account,
} from "@stellar/stellar-sdk";
import prisma from "./db.js";
import { emitSSEEvent } from "./api/routes.js";
import dotenv from "dotenv";
import {
  latestLedgerProcessedGauge,
  networkLatestLedgerGauge,
  syncLatencyGauge,
} from "./metrics.js";
import {
  collateralAddedAfter,
  collectMarketplaceEvents,
  MAX_LEDGER_WINDOW,
  revertLendingState,
} from "./event-sync.js";
import { resolveListingMetadata } from "./ipfs.js";
import redis from "./redis.js";
import { logger } from "./logger.js";

const log = logger.child({ component: "poller" });

dotenv.config();

const RPC_URL =
  process.env.STELLAR_RPC_URL || "https://soroban-testnet.stellar.org";
const CONTRACT_ID = process.env.MARKETPLACE_CONTRACT_ID || "";
const LAUNCHPAD_CONTRACT_ID = process.env.LAUNCHPAD_CONTRACT_ID || "";
const STAKING_CONTRACT_ID = process.env.STAKING_CONTRACT_ID || "";
const LENDING_CONTRACT_ID = process.env.LENDING_CONTRACT_ID || "";
const POLL_INTERVAL = parseInt(process.env.POLL_INTERVAL_MS || "5000");

// Stay this many ledgers behind the network tip to avoid requesting ledgers that
// are not yet available on every Soroban RPC load balancer node.
const LEDGER_LAG_BUFFER = 2;

// Retry back-off base in ms; doubles on each consecutive failure up to MAX_BACKOFF_MS.
const BASE_BACKOFF_MS = 2_000;
const MAX_BACKOFF_MS = 60_000;

let consecutiveErrors = 0;

// Graceful shutdown coordination
let shuttingDown = false;

function getContractIds(): string[] {
  return [CONTRACT_ID, LAUNCHPAD_CONTRACT_ID, STAKING_CONTRACT_ID, LENDING_CONTRACT_ID].filter(
    Boolean,
  );
}

function updateSyncMetrics(
  processedLedger: number,
  networkLatestLedger: number,
) {
  latestLedgerProcessedGauge.set(processedLedger);
  networkLatestLedgerGauge.set(networkLatestLedger);
  syncLatencyGauge.set(Math.max(0, networkLatestLedger - processedLedger));
}

function setupSignalHandlers() {
  const onSignal = (sig: string) => {
    if (shuttingDown) return;
    shuttingDown = true;
    log.info("Received signal, attempting graceful shutdown", { signal: sig });
    // Start async cleanup; don't await here since signals may be re-delivered
    gracefulShutdown().catch((err) => {
      log.error("Graceful shutdown failed", { err });
      process.exit(1);
    });
  };
  process.on("SIGTERM", () => onSignal("SIGTERM"));
  process.on("SIGINT", () => onSignal("SIGINT"));
}

export async function gracefulShutdown(
  prismaClient: { $disconnect?: () => Promise<void> } | null = prisma,
) {
  log.info("Closing resources: Prisma + Redis");
  const cleanup = Promise.allSettled([
    prismaClient && typeof prismaClient.$disconnect === "function"
      ? prismaClient.$disconnect()
      : Promise.resolve(),
    // redis may not be connected in some test environments
    redis && typeof redis.disconnect === "function"
      ? redis.disconnect()
      : Promise.resolve(),
  ]);

  // Timeout fallback: force exit if cleanup hangs
  try {
    await Promise.race([
      cleanup,
      new Promise((_, rej) =>
        setTimeout(() => rej(new Error("shutdown timeout")), 10000),
      ),
    ]);
    log.info("Cleanup complete, exiting");
    process.exit(0);
  } catch (err) {
    log.error("Cleanup timed out or errored", { err });
    process.exit(1);
  }
}

// Register handlers immediately so any external SIGTERM/SIGINT will be caught
setupSignalHandlers();

/**
 * Returns true when the Soroban RPC signals that the requested ledger range is
 * outside the node's available window (JSON-RPC error code -32600).  This
 * happens under load-balancer lag and must NOT trigger a database rollback.
 */
function isRpcOutOfBoundsError(err: unknown): boolean {
  if (!err || typeof err !== "object") return false;
  const e = err as Record<string, unknown>;
  return (
    e["code"] === -32600 ||
    (typeof e["message"] === "string" &&
      (e["message"] as string).includes("start ledger must be between"))
  );
}

const server = new rpc.Server(RPC_URL);

/**
 * Rolls the database back to `safeAtLedger` by deleting all events and
 * listings that were written past that ledger, then resets SyncState.
 * Called when a chain re-org is detected.
 */
export async function revertLedgers(safeAtLedger: number): Promise<void> {
  log.warn("Reorg: rolling back", { safeAtLedger });
  const { dirtyListingIds, dirtyAuctionIds } = await prisma.$transaction(async (tx) => {
    // Read lending collateral changes from the events before they are deleted,
    // so positions can be reverted to their collateral at the safe checkpoint.
    const collateralAdded = await collateralAddedAfter(tx, safeAtLedger);

    // Remove events that occurred after the safe checkpoint
    await tx.marketplaceEvent.deleteMany({
      where: { ledgerSequence: { gt: safeAtLedger } },
    });

    // Remove listings that were first created after the safe checkpoint
    await tx.listing.deleteMany({
      where: { createdAtLedger: { gt: safeAtLedger } },
    });

    // Find listings whose state changed after the safe checkpoint
    // These may have corrupted fields (price, owner, etc.) from rolled-back transactions
    const dirtyListings = await tx.listing.findMany({
      where: { updatedAtLedger: { gt: safeAtLedger } },
      select: { listingId: true },
    });

    // Handle auctions that were updated after the safe checkpoint
    const dirtyAuctions = await tx.auction.findMany({
      where: { updatedAtLedger: { gt: safeAtLedger } },
      select: { auctionId: true },
    });

    // Handle offers that were updated after the safe checkpoint
    // Offers are more complex — delete offers created after safe ledger
    await tx.offer.deleteMany({
      where: { createdAtLedger: { gt: safeAtLedger } },
    });

    // Revert updated offers back to Pending status (conservative approach)
    await tx.offer.updateMany({
      where: { updatedAtLedger: { gt: safeAtLedger } },
      data: { status: "Pending", updatedAtLedger: safeAtLedger },
    });

    // Reset collections deployed after the safe checkpoint
    await tx.collection.deleteMany({
      where: { deployedAtLedger: { gt: safeAtLedger } },
    });

    // Reset staked NFTs updated after the safe checkpoint
    await tx.stakedNFT.deleteMany({
      where: { createdAtLedger: { gt: safeAtLedger } },
    });

    await tx.stakedNFT.updateMany({
      where: { updatedAtLedger: { gt: safeAtLedger } },
      data: { status: "Active", updatedAtLedger: safeAtLedger },
    });

    // Delete lending listings/positions created after the safe checkpoint and
    // revert status changes made after it
    await revertLendingState(tx, safeAtLedger, collateralAdded);

    await tx.whitelistedCurrency.deleteMany({
      where: { addedAtLedger: { gt: safeAtLedger } },
    });

    // Reset the sync cursor
    await tx.syncState.update({
      where: { id: 1 },
      data: { lastLedger: safeAtLedger, lastLedgerHash: null },
    });

    return {
      dirtyListingIds: dirtyListings.map((l: any) => l.listingId),
      dirtyAuctionIds: dirtyAuctions.map((a: any) => a.auctionId),
    };
  });

  // Fetch canonical state from chain outside DB transactions.
  const listingStates = await Promise.all(
    dirtyListingIds.map(async (listingId: bigint) => {
      try {
        return { listingId, chainListing: await fetchListingFromChain(listingId), error: null as unknown };
      } catch (err) {
        return { listingId, chainListing: null, error: err as unknown };
      }
    }),
  );
  const auctionStates = await Promise.all(
    dirtyAuctionIds.map(async (auctionId: bigint) => {
      try {
        return { auctionId, chainAuction: await fetchAuctionFromChain(auctionId), error: null as unknown };
      } catch (err) {
        return { auctionId, chainAuction: null, error: err as unknown };
      }
    }),
  );

  if (listingStates.length > 0 || auctionStates.length > 0) {
    await prisma.$transaction(async (tx) => {
      for (const { listingId, chainListing, error } of listingStates) {
        if (error) {
          log.error("Reorg: failed to fetch listing from chain", { listingId, err: error });
          await tx.listing.update({
            where: { listingId },
            data: { status: "Cancelled", updatedAtLedger: safeAtLedger },
          });
          continue;
        }
        if (chainListing && chainListing.artist) {
          await tx.listing.update({
            where: { listingId },
            data: {
              artist: chainListing.artist.toString(),
              owner: chainListing.owner ? chainListing.owner.toString() : null,
              price: chainListing.price.toString(),
              currency: chainListing.currency.toString(),
              collection: chainListing.collection.toString(),
              nftTokenId: BigInt(chainListing.token_id),
              token: chainListing.token.toString(),
              status: chainListing.owner ? "Sold" : "Active",
              recipients: chainListing.recipients.map((r: any) => ({
                address: r.address.toString(),
                percentage: Number(r.percentage),
              })),
              updatedAtLedger: safeAtLedger,
            },
          });
          log.info("Reorg: reverted listing to canonical on-chain state", { listingId });
        } else {
          await tx.listing.update({
            where: { listingId },
            data: { status: "Cancelled", updatedAtLedger: safeAtLedger },
          });
          log.warn("Reorg: listing not found on chain, marked as Cancelled", { listingId });
        }
      }

      for (const { auctionId, chainAuction, error } of auctionStates) {
        if (error) {
          log.error("Reorg: failed to fetch auction from chain", { auctionId, err: error });
          await tx.auction.update({
            where: { auctionId },
            data: { status: "Cancelled", updatedAtLedger: safeAtLedger },
          });
          continue;
        }
        if (chainAuction && chainAuction.creator) {
          await tx.auction.update({
            where: { auctionId },
            data: {
              creator: chainAuction.creator.toString(),
              collection: chainAuction.collection.toString(),
              nftTokenId: BigInt(chainAuction.token_id),
              token: chainAuction.token.toString(),
              reservePrice: chainAuction.reserve_price.toString(),
              highestBid: chainAuction.highest_bid?.toString() || "0",
              highestBidder: chainAuction.highest_bidder?.toString() || null,
              endTime: BigInt(chainAuction.end_time),
              status: "Active",
              recipients: chainAuction.recipients.map((r: any) => ({
                address: r.address.toString(),
                percentage: Number(r.percentage),
              })),
              updatedAtLedger: safeAtLedger,
            },
          });
          log.info("Reorg: reverted auction to canonical on-chain state", { auctionId });
        } else {
          await tx.auction.update({
            where: { auctionId },
            data: { status: "Cancelled", updatedAtLedger: safeAtLedger },
          });
          log.warn("Reorg: auction not found on chain, marked as Cancelled", { auctionId });
        }
      }
    });
  }

  // Invalidate cached data that may be stale after the rollback
  if (redis && redis.isReady) {
    try {
      await redis.flushDb();
      log.info("Reorg: Redis cache invalidated after rollback");
    } catch (err) {
      log.warn("Reorg: failed to invalidate Redis cache", { err });
    }
  }

  log.info("Reorg: rollback complete", { resumeFromLedger: safeAtLedger + 1 });
}

/** SyncState fields for a ledger advance; omits hash when fetch failed so we keep the prior checkpoint. */
export function buildSyncStateLedgerData(
  lastLedger: number,
  ledgerHash: string | null,
): { lastLedger: number; lastLedgerHash?: string } {
  if (ledgerHash !== null) {
    return { lastLedger, lastLedgerHash: ledgerHash };
  }
  return { lastLedger };
}

export async function validateHashContinuity(
  syncState: { lastLedger: number; lastLedgerHash: string | null },
  rpcServer: rpc.Server,
): Promise<boolean> {
  // No stored hash (initial sync or prior hash fetch failure) — cannot detect re-org.
  if (syncState.lastLedger > 0 && syncState.lastLedgerHash) {
    try {
      const ledgersRes = await rpcServer.getLedgers({
        startLedger: syncState.lastLedger,
        pagination: { limit: 1 },
      });
      if (ledgersRes.ledgers && ledgersRes.ledgers.length > 0) {
        const networkLedger = ledgersRes.ledgers[0];
        if (networkLedger.hash !== syncState.lastLedgerHash) {
          log.warn("Chain re-org detected", {
            ledger: syncState.lastLedger,
            dbHash: syncState.lastLedgerHash,
            networkHash: networkLedger.hash,
          });
          const toLedger = Math.max(0, syncState.lastLedger - 1);
          await revertLedgers(toLedger);
          return false;
        }
      }
    } catch (err) {
      log.error("Error validating ledger hash continuity", {
        ledger: syncState.lastLedger,
        err,
      });
    }
  }
  return true;
}

export async function startPolling() {
  const contractIds = getContractIds();
  if (contractIds.length === 0) {
    throw new Error(
      "At least one of MARKETPLACE_CONTRACT_ID or LAUNCHPAD_CONTRACT_ID must be set",
    );
  }

  log.info("Starting indexer poller", { contractIds });

  while (!shuttingDown) {
    try {
      // 1. Get last indexed ledger — upsert avoids a unique-constraint violation
      //    when two instances start simultaneously (race between findUnique + create).
      let syncState = await prisma.syncState.upsert({
        where: { id: 1 },
        create: { id: 1, lastLedger: 0, lastLedgerHash: null },
        update: {},
      });

      // 2. Validate hash continuity on every poll
      const isContinuous = await validateHashContinuity(syncState, server);
      if (!isContinuous) {
        continue; // Restart the loop immediately with the reverted state
      }

      // 3. Resolve start ledger, clamping to the safe RPC window on every poll
      let networkLatestLedger: number;
      try {
        const latestRes = await server.getLatestLedger();
        networkLatestLedger = latestRes.sequence;
      } catch (err) {
        log.error("Failed to fetch latest ledger", { err });
        throw err;
      }

      networkLatestLedgerGauge.set(networkLatestLedger);

      // Stay a few ledgers behind the tip so all load-balancer nodes have
      // fully committed these ledgers before we request them.
      const effectiveLatestLedger = Math.max(
        0,
        networkLatestLedger - LEDGER_LAG_BUFFER,
      );

      if (
        syncState.lastLedger > 0 &&
        effectiveLatestLedger < syncState.lastLedger
      ) {
        // The RPC appears to be lagging behind our indexed state.  This is a
        // transient load-balancer condition, NOT a chain re-org — real re-orgs
        // are detected below via hash comparison.  Skip this poll iteration.
        log.warn("Effective latest ledger behind indexed state — possible RPC lag, skipping poll", {
indexedLedger: syncState.lastLedger,
          networkLatestLedger,
          effectiveLatestLedger
});
        await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL));
        continue;
      }

      const windowFloor = networkLatestLedger - MAX_LEDGER_WINDOW;
      let startLedger = syncState.lastLedger + 1;
      let skippedRange: { from: number; to: number } | null = null;
      if (startLedger < windowFloor) {
        skippedRange = { from: startLedger, to: windowFloor - 1 };
        log.warn("Skipping ledger gap outside the live RPC window", {
skippedRange,
          windowFloor,
          networkLatest: networkLatestLedger
});
        startLedger = windowFloor;
        // Persist the reset so future polls don't re-request the stale range.
        const resetState = await prisma.syncState.update({
          where: { id: 1 },
          data: { lastLedger: windowFloor - 1, lastLedgerHash: null },
        });

        syncState = resetState;
      }
      const decodedEvents = await collectMarketplaceEvents(
        server,
        contractIds,
        startLedger,
        effectiveLatestLedger,
        async (rawEvent, err) => {
          const ledger = (rawEvent as { ledger?: unknown })?.ledger;
          await recordIndexerError(
            {
              eventType: "DECODE_ERROR",
              ledgerSequence: typeof ledger === "number" ? ledger : undefined,
              data: rawEvent,
            },
            err,
            prisma,
          );
        },
      );

      let latestHash: string | null = null;
      if (decodedEvents.length > 0) {
        const maxLedger = Math.max(
          ...decodedEvents.map((event) => event.ledgerSequence),
        );
        try {
          const ledgersRes = await server.getLedgers({
            startLedger: maxLedger,
            pagination: { limit: 1 },
          });
          if (ledgersRes.ledgers && ledgersRes.ledgers.length > 0) {
            latestHash = ledgersRes.ledgers[0].hash;
          }
        } catch (err) {
          log.error("Failed to fetch hash for ledger", { ledger: maxLedger, err });
        }

        const { updatedState, newEvents } = await indexEventBatch(
          decodedEvents,
          maxLedger,
          latestHash,
        );

        updateSyncMetrics(updatedState.lastLedger, networkLatestLedger);

        for (const ev of newEvents) {
          try {
            emitSSEEvent(ev);
          } catch (sseErr) {
            log.error("Failed to emit SSE event", {
              eventType: ev?.eventType,
              err: sseErr,
            });
          }
        }
      } else if (effectiveLatestLedger > syncState.lastLedger) {
        try {
          const ledgersRes = await server.getLedgers({
            startLedger: effectiveLatestLedger,
            pagination: { limit: 1 },
          });
          if (ledgersRes.ledgers && ledgersRes.ledgers.length > 0) {
            latestHash = ledgersRes.ledgers[0].hash;
          }
        } catch (err) {
          log.error("Failed to fetch hash for latest network ledger", {
            ledger: effectiveLatestLedger,
            err,
          });
        }

        const updatedState = await prisma.syncState.update({
          where: { id: 1 },
          data: buildSyncStateLedgerData(effectiveLatestLedger, latestHash),
        });

        updateSyncMetrics(updatedState.lastLedger, networkLatestLedger);
      } else {
        updateSyncMetrics(syncState.lastLedger, networkLatestLedger);
      }

      consecutiveErrors = 0;
    } catch (error) {
      // RPC out-of-bounds (-32600): the requested ledger is outside the node's
      // available window.  This is transient load-balancer lag — skip the poll
      // cycle without touching the database.
      if (isRpcOutOfBoundsError(error)) {
        log.warn("RPC out-of-bounds error (-32600) — skipping poll cycle, no DB rollback", {
          error: error instanceof Error ? error.message : String(error),
        });
        await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL));
        continue;
      }

      consecutiveErrors += 1;
      const backoff = Math.min(
        BASE_BACKOFF_MS * Math.pow(2, consecutiveErrors - 1),
        MAX_BACKOFF_MS,
      );
      log.error("Error in polling loop", {
        consecutiveErrors,
        backoffMs: backoff,
        error: error instanceof Error ? error.message : String(error),
        stack: error instanceof Error ? error.stack : undefined,
      });
      await new Promise((resolve) => setTimeout(resolve, backoff));
      continue;
    }

    consecutiveErrors = 0;
    await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL));
  }

  // If the loop exited due to shutdown signal, ensure resources are cleaned
  if (shuttingDown) {
    await gracefulShutdown();
  }
}

async function fetchListingFromChain(listingId: bigint): Promise<any | null> {
  if (!CONTRACT_ID) return null;
  try {
    const rpcServer = new rpc.Server(RPC_URL, {
      allowHttp: RPC_URL.startsWith("http://"),
    });
    const contract = new Contract(CONTRACT_ID);
    const dummy = Keypair.random();
    const account = await rpcServer
      .getAccount(dummy.publicKey())
      .catch(() => new Account(dummy.publicKey(), "0"));
    const tx = new TransactionBuilder(account, {
      fee: "10000",
      networkPassphrase:
        process.env.STELLAR_NETWORK_PASSPHRASE ||
        "Test SDF Network ; September 2015",
    })
      .addOperation(
        contract.call(
          "get_listing",
          nativeToScVal(Number(listingId), { type: "u64" }),
        ),
      )
      .setTimeout(30)
      .build();

    const simResult = await rpcServer.simulateTransaction(tx);
    if (rpc.Api.isSimulationSuccess(simResult)) {
      const retVal = simResult.result?.retval;
      if (retVal) {
        return scValToNative(retVal);
      }
    }
  } catch (err) {
    log.error("Failed to fetch listing from chain", { listingId, err });
  }
  return null;
}

async function fetchAuctionFromChain(auctionId: bigint): Promise<any | null> {
  if (!CONTRACT_ID) return null;
  try {
    const rpcServer = new rpc.Server(RPC_URL, {
      allowHttp: RPC_URL.startsWith("http://"),
    });
    const contract = new Contract(CONTRACT_ID);
    const dummy = Keypair.random();
    const account = await rpcServer
      .getAccount(dummy.publicKey())
      .catch(() => new Account(dummy.publicKey(), "0"));
    const tx = new TransactionBuilder(account, {
      fee: "10000",
      networkPassphrase:
        process.env.STELLAR_NETWORK_PASSPHRASE ||
        "Test SDF Network ; September 2015",
    })
      .addOperation(
        contract.call(
          "get_auction",
          nativeToScVal(Number(auctionId), { type: "u64" }),
        ),
      )
      .setTimeout(30)
      .build();

    const simResult = await rpcServer.simulateTransaction(tx);
    if (rpc.Api.isSimulationSuccess(simResult)) {
      const retVal = simResult.result?.retval;
      if (retVal) {
        return scValToNative(retVal);
      }
    }
  } catch (err) {
    log.error("Failed to fetch auction from chain", { auctionId, err });
  }
  return null;
}

async function fetchTokenUri(
  collectionId: string,
  tokenId: bigint,
): Promise<string | null> {
  try {
    const rpcServer = new rpc.Server(RPC_URL, { allowHttp: false });
    const contract = new Contract(collectionId);
    const dummy = Keypair.random();
    const account = await rpcServer
      .getAccount(dummy.publicKey())
      .catch(() => new Account(dummy.publicKey(), "0"));
    const tx = new TransactionBuilder(account, {
      fee: "10000",
      networkPassphrase:
        process.env.STELLAR_NETWORK_PASSPHRASE ||
        "Test SDF Network ; September 2015",
    })
      .addOperation(
        contract.call(
          "token_uri",
          nativeToScVal(Number(tokenId), { type: "u64" }),
        ),
      )
      .setTimeout(30)
      .build();

    const simResult = await rpcServer.simulateTransaction(tx);
    if (rpc.Api.isSimulationSuccess(simResult)) {
      const retVal = simResult.result?.retval;
      if (retVal) {
        return scValToNative(retVal)?.toString() || null;
      }
    }
  } catch (err) {
    log.error("Failed to fetch token URI", { collectionId, tokenId, err });
  }
  return null;
}

export async function applyDecodedEvents(decodedEvents: any[], tx: any) {
  const conditions = decodedEvents.map((event) => ({
    listingId: event.listingId ?? null,
    eventType: event.eventType,
    ledgerSequence: event.ledgerSequence,
  }));

  const existing = conditions.length
    ? await tx.marketplaceEvent.findMany({
        where: { OR: conditions },
        select: { listingId: true, eventType: true, ledgerSequence: true },
      })
    : [];

  const existingSet = new Set(
    existing.map(
      (event: any) =>
        `${event.listingId ?? "null"}|${event.eventType}|${event.ledgerSequence}`,
    ),
  );

  const toInsert = decodedEvents.filter(
    (event: any) =>
      !existingSet.has(
        `${event.listingId ?? "null"}|${event.eventType}|${event.ledgerSequence}`,
      ),
  );

  // Each event is applied inside its own SAVEPOINT (#1174): a data error in one
  // event rolls back only that event's writes, is dead-lettered, and the rest
  // of the batch still commits together with the cursor advance.
  const applied: any[] = [];
  for (let i = 0; i < toInsert.length; i++) {
    const event = toInsert[i];
    const ok = await applyEventIsolated(event, tx, `ev_${i}`, async () => {
      // Per-event insert keeps the audit row atomic with the event's side
      // effects. skipDuplicates preserves the previous createMany semantics for
      // events that share (listingId, eventType, ledgerSequence) in one batch.
      await tx.marketplaceEvent.createMany({
        data: [
          {
            listingId: event.listingId,
            eventType: event.eventType,
            actor: event.actor,
            data: event.data,
            ledgerSequence: event.ledgerSequence,
          },
        ],
        skipDuplicates: true,
      });
      await processEvent(event, tx, true, (event as any).__prefetched);
    });
    if (ok) applied.push(event);
  }

  return applied;
}

// Prisma error codes that are raised as PrismaClientKnownRequestError but are
// really infrastructure / transient conditions, so the batch must retry.
// P1xxx: connection/database availability; P2024: connection pool timeout;
// P2028: transaction API error (e.g. interactive tx expired); P2034: write
// conflict or deadlock.
const INFRA_PRISMA_CODES = new Set(["P2024", "P2028", "P2034"]);

// JS error types thrown by decoding/shape handling of a malformed event payload
// (e.g. BigInt(undefined), reading a field of a missing struct, Number range).
const DATA_JS_ERROR_NAMES = new Set([
  "TypeError",
  "SyntaxError",
  "RangeError",
  "EventDecodeError",
]);

/**
 * Classifies an error raised while applying a single event (#1174).
 *
 * The codebase has no explicit data-vs-infrastructure error taxonomy, so this
 * is a deliberately conservative heuristic (duck-typed on `name`/`code` so it
 * does not depend on the generated Prisma client being importable):
 *  - data error (skip + dead-letter): PrismaClientKnownRequestError with a
 *    P2xxx code other than the transient ones above (constraint, missing
 *    record, value too long, ...), PrismaClientValidationError (the payload
 *    produced an invalid query), and decode/shape errors (TypeError,
 *    SyntaxError, RangeError, EventDecodeError).
 *  - anything else (PrismaClientInitializationError, RustPanic,
 *    UnknownRequestError, network/RPC errors, plain Error) is treated as
 *    infrastructure: it is rethrown so the whole batch rolls back, the cursor
 *    does not move, and the poll loop retries with back-off.
 */
export function isDataError(err: unknown): boolean {
  if (!err || typeof err !== "object") return false;
  const name = (err as { name?: unknown }).name;
  const code = (err as { code?: unknown }).code;
  if (name === "PrismaClientKnownRequestError") {
    return (
      typeof code === "string" &&
      code.startsWith("P2") &&
      !INFRA_PRISMA_CODES.has(code)
    );
  }
  if (name === "PrismaClientValidationError") return true;
  return typeof name === "string" && DATA_JS_ERROR_NAMES.has(name);
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

// Json columns cannot hold BigInt; normalise the payload so the dead-letter
// write does not fail on exactly the kind of event it is meant to capture.
function toJsonSafe(value: unknown): unknown {
  if (value === undefined) return null;
  try {
    return JSON.parse(
      JSON.stringify(value, (_k, v) => (typeof v === "bigint" ? v.toString() : v)),
    );
  } catch {
    return { unserializable: String(value) };
  }
}

function toBigIntOrNull(value: unknown): bigint | null {
  if (typeof value === "bigint") return value;
  if (typeof value === "number" && Number.isSafeInteger(value)) return BigInt(value);
  if (typeof value === "string" && /^-?\d+$/.test(value)) return BigInt(value);
  return null;
}

/**
 * Persists a dead-letter row for a failed event. Never throws: a failure here
 * (missing table, DB hiccup) is logged and swallowed so it cannot crash the
 * poll loop. When running inside a transaction the write is wrapped in its own
 * savepoint so a failed INSERT does not abort the surrounding transaction.
 */
export async function recordIndexerError(
  event: any,
  err: unknown,
  db: any,
  savepoint?: string,
): Promise<void> {
  const data = {
    eventType:
      typeof event?.eventType === "string" ? event.eventType : "unknown",
    listingId: toBigIntOrNull(event?.listingId),
    ledgerSequence: Number.isSafeInteger(event?.ledgerSequence)
      ? event.ledgerSequence
      : null,
    payload: toJsonSafe(event?.data) as any,
    error: errorMessage(err).slice(0, 10_000),
  };
  try {
    if (savepoint) await db.$executeRawUnsafe(`SAVEPOINT ${savepoint}`);
    await db.indexerError.create({ data });
    if (savepoint) await db.$executeRawUnsafe(`RELEASE SAVEPOINT ${savepoint}`);
  } catch (deadLetterErr) {
    if (savepoint) {
      try {
        await db.$executeRawUnsafe(`ROLLBACK TO SAVEPOINT ${savepoint}`);
      } catch (rollbackErr) {
        log.error("Failed to roll back dead-letter savepoint", {
          error: errorMessage(rollbackErr),
        });
      }
    }
    log.error("Failed to record dead-letter entry", {
      eventType: event?.eventType,
      listingId: event?.listingId,
      ledgerSequence: event?.ledgerSequence,
      error: errorMessage(deadLetterErr),
    });
  }
}

/**
 * Runs `work` for one event inside `SAVEPOINT <name>` on transaction `tx`.
 * Returns true when the event was applied. On a data error the savepoint is
 * rolled back (Postgres would otherwise reject every later statement in the
 * transaction), the failure is logged and dead-lettered, and false is
 * returned. Infrastructure errors are rethrown after rolling back the
 * savepoint so the caller's batch transaction fails and retries.
 */
async function applyEventIsolated(
  event: any,
  tx: any,
  savepoint: string,
  work: () => Promise<void>,
): Promise<boolean> {
  await tx.$executeRawUnsafe(`SAVEPOINT ${savepoint}`);
  try {
    await work();
    await tx.$executeRawUnsafe(`RELEASE SAVEPOINT ${savepoint}`);
    return true;
  } catch (err) {
    if (!isDataError(err)) throw err;
    await tx.$executeRawUnsafe(`ROLLBACK TO SAVEPOINT ${savepoint}`);
    log.error("Failed to process event; skipped and recorded in IndexerError", {
      eventType: event?.eventType,
      listingId: event?.listingId,
      ledgerSequence: event?.ledgerSequence,
      error: errorMessage(err),
    });
    await recordIndexerError(event, err, tx, `${savepoint}_dl`);
    return false;
  }
}

/**
 * Processes a batch of events with per-event error isolation (#1174).
 *
 * With a transaction client each event runs in its own savepoint on that
 * transaction; without one each event gets its own short transaction. Data
 * errors are logged, dead-lettered and skipped; infrastructure errors are
 * rethrown (see `isDataError`). Returns the events that were applied.
 */
export async function processEvents(events: any[], tx?: any): Promise<any[]> {
  const applied: any[] = [];
  for (let i = 0; i < events.length; i++) {
    const event = events[i];
    let prefetched: any;
    try {
      const map = await prefetchEventData([event]);
      prefetched = map.get(0);
    } catch (err) {
      log.error('Failed to prefetch event data', { eventType: event?.eventType, listingId: event?.listingId, err });
    }
    if (tx) {
      const ok = await applyEventIsolated(event, tx, `ev_${i}`, () =>
        processEvent(event, tx, false, prefetched),
      );
      if (ok) applied.push(event);
      continue;
    }
    try {
      await prisma.$transaction((client: any) => processEvent(event, client, false, prefetched));
      applied.push(event);
    } catch (err) {
      if (!isDataError(err)) throw err;
      log.error("Failed to process event; skipped and recorded in IndexerError", {
        eventType: event?.eventType,
        listingId: event?.listingId,
        ledgerSequence: event?.ledgerSequence,
        error: errorMessage(err),
      });
      await recordIndexerError(event, err, prisma);
    }
  }
  return applied;
}

/**
 * Applies one polled batch and advances the sync cursor in a single
 * transaction. Malformed events are isolated per event (savepoints inside
 * `applyDecodedEvents`), so the cursor still moves past them; an
 * infrastructure error rolls back the whole batch, cursor included, so the
 * next poll retries the same range.
 */
export async function indexEventBatch(
  decodedEvents: any[],
  maxLedger: number,
  latestHash: string | null,
): Promise<{ updatedState: any; newEvents: any[] }> {
  const prefetched = await prefetchEventData(decodedEvents);
  for (let i = 0; i < decodedEvents.length; i++) {
    const p = prefetched.get(i);
    if (p) (decodedEvents[i] as any).__prefetched = p;
  }
  return prisma.$transaction(async (tx) => {
    const toInsert = await applyDecodedEvents(decodedEvents, tx);
    const updated = await tx.syncState.update({
      where: { id: 1 },
      data: buildSyncStateLedgerData(maxLedger, latestHash),
    });
    return { updatedState: updated, newEvents: toInsert };
  });
}

// Runs `work` atomically. When the caller already holds a transaction client
// (applyDecodedEvents passes one in), reuse it: Prisma does not allow nesting
// $transaction on a transaction client.
async function withTransaction<T>(
  tx: any,
  work: (client: any) => Promise<T>,
): Promise<T> {
  return tx ? work(tx) : prisma.$transaction((client) => work(client));
}

type PrefetchedEventData = {
  chainListing?: any | null;
  chainAuction?: any | null;
  metadata?: { category: string | null; title: string | null; description: string | null; artistName: string | null; metadataCid: string | null } | null;
};

async function prefetchListingData(listingId: bigint, collection: string, nftTokenId: bigint): Promise<PrefetchedEventData> {
  const chainListing = await fetchListingFromChain(listingId);
  const resolvedCollection = chainListing?.collection?.toString?.() || collection;
  const resolvedTokenId = chainListing?.token_id !== undefined ? BigInt(chainListing.token_id) : nftTokenId;
  const metadataCid = resolvedCollection && resolvedTokenId !== undefined
    ? await fetchTokenUri(resolvedCollection, resolvedTokenId)
    : null;
  const meta = await resolveListingMetadata(metadataCid);
  return {
    chainListing,
    metadata: {
      category: meta?.category ?? null,
      title: meta?.title ?? null,
      description: meta?.description ?? null,
      artistName: meta?.artistName ?? null,
      metadataCid,
    },
  };
}

async function prefetchAuctionData(auctionId: bigint, collection: string, nftTokenId: bigint): Promise<PrefetchedEventData> {
  const chainAuction = await fetchAuctionFromChain(auctionId);
  const resolvedCollection = chainAuction?.collection?.toString?.() || collection;
  const resolvedTokenId = chainAuction?.token_id !== undefined ? BigInt(chainAuction.token_id) : nftTokenId;
  const metadataCid = resolvedCollection && resolvedTokenId !== undefined
    ? await fetchTokenUri(resolvedCollection, resolvedTokenId)
    : null;
  return { chainAuction, metadata: { category: null, title: null, description: null, artistName: null, metadataCid } };
}

export async function prefetchEventData(events: any[]): Promise<Map<number, PrefetchedEventData>> {
  const prefetched = new Map<number, PrefetchedEventData>();
  await Promise.all(
    events.map(async (event, index) => {
      try {
        if (event.eventType === 'LISTING_CREATED') {
          const data = event.data || {};
          const collection = data.collection?.toString?.() || data.collection || '';
          const nftTokenId = BigInt(data.token_id ?? 0);
          prefetched.set(index, await prefetchListingData(BigInt(event.listingId), collection, nftTokenId));
        } else if (event.eventType === 'AUCTION_CREATED') {
          const data = event.data || {};
          const collection = data.collection?.toString?.() || data.collection || '';
          const nftTokenId = BigInt(data.token_id ?? 0);
          prefetched.set(index, await prefetchAuctionData(BigInt(event.listingId), collection, nftTokenId));
        }
      } catch (err) {
        log.error('Failed to prefetch event data', { eventType: event.eventType, listingId: event.listingId, err });
      }
    }),
  );
  return prefetched;
}

export async function processEvent(event: any, tx?: any, skipInsert = false, prefetched?: PrefetchedEventData) {
  const { eventType, listingId, actor, ledgerSequence, data } = event;

  const db = tx ?? prisma;

  if (!skipInsert) {
    await db.marketplaceEvent.create({
      data: {
        listingId,
        eventType,
        actor,
        ledgerSequence,
        data,
      },
    });
  }

  // Handle deploy events (no listingId — collection & staking pool deployments)
  if (
    eventType === "DEPLOY_NORMAL_721" ||
    eventType === "DEPLOY_NORMAL_1155" ||
    eventType === "DEPLOY_LAZY_721" ||
    eventType === "DEPLOY_LAZY_1155" ||
    eventType === "DEPLOY_STAKING_POOL" ||
    eventType === "STAKING_POOL_DEPLOYED"
  ) {
    const kindMap: Record<string, string> = {
      DEPLOY_NORMAL_721: "normal_721",
      DEPLOY_NORMAL_1155: "normal_1155",
      DEPLOY_LAZY_721: "lazy_721",
      DEPLOY_LAZY_1155: "lazy_1155",
      DEPLOY_STAKING_POOL: "staking_pool",
      STAKING_POOL_DEPLOYED: "staking_pool",
    };
    const rawData = Array.isArray(data) ? data : [];
    const creatorAddr =
      (Array.isArray(data) ? data[0]?.toString() : data?.creator?.toString()) || actor;
    let contractAddr = "";
    let name: string | null = null;

    if (
      eventType === "DEPLOY_STAKING_POOL" ||
      eventType === "STAKING_POOL_DEPLOYED"
    ) {
      if (Array.isArray(data)) {
        name = data[1]?.toString() ?? null;
        contractAddr = data[2]?.toString() || "";
      } else if (data && typeof data === "object") {
        name = (data.nft_address ?? data.nftAddress)?.toString() ?? null;
        contractAddr = (data.pool_address ?? data.poolAddress)?.toString() || "";
      }
    } else {
      contractAddr = rawData[1]?.toString() || "";
    }

    if (contractAddr) {
      await db.collection.upsert({
        where: { contractAddress: contractAddr },
        create: {
          contractAddress: contractAddr,
          kind: kindMap[eventType],
          creator: creatorAddr,
          name,
          deployedAtLedger: ledgerSequence,
        },
        update: {
          creator: creatorAddr,
          name: name ?? undefined,
          deployedAtLedger: ledgerSequence,
        },
      });
    }
    return;
  }

  // Handle currency whitelist events — these carry no listingId
  if (
    eventType === "CURRENCY_WHITELISTED" ||
    eventType === "CurrencyWhitelisted"
  ) {
    const address =
      data.currency?.toString() ||
      data.address?.toString() ||
      data.token?.toString() ||
      "";
    if (address) {
      await db.whitelistedCurrency.upsert({
        where: { address },
        create: {
          address,
          symbol: data.symbol?.toString() || null,
          name: data.name?.toString() || null,
          decimals: data.decimals ? Number(data.decimals) : 7,
          enabled: true,
          addedAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          enabled: true,
          symbol: data.symbol?.toString() || undefined,
          updatedAtLedger: ledgerSequence,
        },
      });
    }
    if (!tx) emitSSEEvent(event);
    return;
  }

  if (eventType === "CURRENCY_REMOVED" || eventType === "CurrencyRemoved") {
    const address =
      data.currency?.toString() ||
      data.address?.toString() ||
      data.token?.toString() ||
      "";
    if (address) {
      await db.whitelistedCurrency.updateMany({
        where: { address },
        data: {
          enabled: false,
          updatedAtLedger: ledgerSequence,
        },
      });
    }
    if (!tx) emitSSEEvent(event);
    return;
  }

  // Update Listing/Position state based on event type
  // Lending position liquidation carries a position_id mapped to listingId by the parser,
  // so we guard here for all remaining event types that require an entity id.
  if (
    !listingId &&
    !event.positionId &&
    !data?.position_id &&
    !data?.listing_id &&
    eventType !== "CONFIG_UPDATED"
  )
    return;

  switch (eventType) {
    case "LISTING_CREATED": {
      let chainListing = prefetched?.chainListing ?? (await fetchListingFromChain(listingId));
      if (chainListing && !chainListing.artist) {
        chainListing = null;
      }

      const artist = chainListing
        ? chainListing.artist.toString()
        : data.artist;
      const price = chainListing ? chainListing.price.toString() : data.price;
      const currency = chainListing
        ? chainListing.currency.toString()
        : data.currency;
      const collection = chainListing
        ? chainListing.collection.toString()
        : data.collection;
      const nftTokenId = chainListing
        ? BigInt(chainListing.token_id)
        : BigInt(data.token_id);
      const token = chainListing
        ? chainListing.token.toString()
        : data.token || "";

      const recipients = chainListing
        ? chainListing.recipients.map((r: any) => ({
            address: r.address.toString(),
            percentage: Number(r.percentage),
          }))
        : (data.recipients || []).map((r: any) => ({
            address: r.address?.toString() || r.address,
            percentage: Number(r.percentage),
          }));

      const metadataCid = prefetched?.metadata?.metadataCid ?? await fetchTokenUri(collection, nftTokenId);
      const meta = prefetched?.metadata ?? await resolveListingMetadata(metadataCid);
      const category = meta?.category ?? null;
      const title = meta?.title ?? null;
      const description = meta?.description ?? null;
      const artistName = meta?.artistName ?? null;

      await db.listing.upsert({
        where: { listingId },
        create: {
          listingId,
          artist,
          owner: null,
          price,
          currency,
          collection,
          nftTokenId,
          token,
          metadataCid,
          category,
          title,
          description,
          artistName,
          status: "Active",
          recipients,
          createdAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          artist,
          price,
          collection,
          nftTokenId,
          metadataCid,
          category,
          title,
          description,
          artistName,
          status: "Active",
          recipients,
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "LISTING_UPDATED": {
      const { count } = await db.listing.updateMany({
        where: { listingId },
        data: {
          price: data.new_price,
          collection: data.collection,
          nftTokenId: BigInt(data.token_id || 0),
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("LISTING_UPDATED: listing not found", { listingId, ledgerSequence });
      break;
    }

    case "ARTWORK_SOLD": {
      const { count } = await db.listing.updateMany({
        where: { listingId },
        data: {
          status: "Sold",
          owner: data.buyer,
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.error("ARTWORK_SOLD: listing not found — sale not recorded", { listingId, ledgerSequence });
      break;
    }

    case "LISTING_CANCELLED": {
      const { count } = await db.listing.updateMany({
        where: { listingId },
        data: {
          status: "Cancelled",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("LISTING_CANCELLED: listing not found", { listingId, ledgerSequence });
      break;
    }

    case "AUCTION_CREATED": {
      let chainAuction = prefetched?.chainAuction ?? (await fetchAuctionFromChain(listingId));
      if (chainAuction && !chainAuction.creator) {
        chainAuction = null;
      }

      const creator = chainAuction
        ? chainAuction.creator.toString()
        : data.creator;
      const reservePrice = chainAuction
        ? chainAuction.reserve_price.toString()
        : data.reserve_price || "0";
      const token = chainAuction
        ? chainAuction.token.toString()
        : data.token || "";
      const endTime = chainAuction
        ? BigInt(chainAuction.end_time)
        : BigInt(data.end_time || 0);
      const collection = chainAuction
        ? chainAuction.collection.toString()
        : data.collection;
      const nftTokenId = chainAuction
        ? BigInt(chainAuction.token_id)
        : BigInt(data.token_id || 0);
      const recipients = chainAuction
        ? chainAuction.recipients.map((r: any) => ({
            address: r.address.toString(),
            percentage: Number(r.percentage),
          }))
        : [];

      const metadataCid = prefetched?.metadata?.metadataCid ?? await fetchTokenUri(collection, nftTokenId);

      await db.auction.upsert({
        where: { auctionId: listingId },
        create: {
          auctionId: listingId,
          creator,
          collection,
          nftTokenId,
          token,
          metadataCid,
          reservePrice,
          highestBid: "0",
          highestBidder: null,
          endTime,
          status: "Active",
          recipients,
          createdAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          creator,
          collection,
          nftTokenId,
          token,
          metadataCid,
          reservePrice,
          endTime,
          status: "Active",
          recipients,
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "BID_PLACED": {
      const { count } = await db.auction.updateMany({
        where: { auctionId: listingId },
        data: {
          highestBid: data.bid_amount,
          highestBidder: data.bidder,
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("BID_PLACED: auction not found", { listingId, ledgerSequence });
      break;
    }

    case "AUCTION_RESOLVED": {
      const { count } = await db.auction.updateMany({
        where: { auctionId: listingId },
        data: {
          status: "Finalized",
          highestBid: data.amount,
          highestBidder: data.winner || null,
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.error("AUCTION_RESOLVED: auction not found — resolution not recorded", { listingId, ledgerSequence });
      break;
    }

    case "AUCTION_CANCELLED": {
      const { count } = await db.auction.updateMany({
        where: { auctionId: listingId },
        data: {
          status: "Cancelled",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("AUCTION_CANCELLED: auction not found", { listingId, ledgerSequence });
      break;
    }

    case "OFFER_MADE": {
      await db.offer.upsert({
        where: { offerId: BigInt(data.offer_id) },
        create: {
          offerId: BigInt(data.offer_id),
          listingId: BigInt(data.listing_id),
          offerer: data.offerer,
          amount: data.amount,
          token: data.token,
          status: "Pending",
          createdAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          listingId: BigInt(data.listing_id),
          offerer: data.offerer,
          amount: data.amount,
          token: data.token,
          status: "Pending",
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "OFFER_ACCEPTED": {
      const { count: offerCount } = await db.offer.updateMany({
        where: { offerId: BigInt(data.offer_id) },
        data: {
          status: "Accepted",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (offerCount === 0)
        log.warn("OFFER_ACCEPTED: offer not found — proceeding to update listing", { offerId: data.offer_id, listingId: data.listing_id, ledgerSequence });
      const { count: listingCount } = await db.listing.updateMany({
        where: { listingId: BigInt(data.listing_id) },
        data: {
          status: "Sold",
          owner: data.offerer,
          updatedAtLedger: ledgerSequence,
        },
      });
      if (listingCount === 0)
        log.error("OFFER_ACCEPTED: listing not found — offer accepted but listing not updated", { listingId: data.listing_id, offerId: data.offer_id, ledgerSequence });
      break;
    }

    case "OFFER_REJECTED": {
      const { count } = await db.offer.updateMany({
        where: { offerId: BigInt(data.offer_id) },
        data: {
          status: "Rejected",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("OFFER_REJECTED: offer not found", { offerId: data.offer_id, ledgerSequence });
      break;
    }

    case "OFFER_WITHDRAWN": {
      const { count } = await db.offer.updateMany({
        where: { offerId: BigInt(data.offer_id) },
        data: {
          status: "Withdrawn",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0)
        log.warn("OFFER_WITHDRAWN: offer not found", { offerId: data.offer_id, ledgerSequence });
      break;
    }

    case "NFT_STAKED": {
      const tokenAddress =
        data.token_address?.toString() || data.token_address || "";
      const tokenId = BigInt(data.token_id ?? 0);
      const collection = data.collection?.toString() || "";
      const stakedAt = data.timestamp
        ? new Date(Number(data.timestamp) * 1000)
        : new Date();

      await db.stakedNFT.upsert({
        where: {
          owner_tokenAddress_tokenId: {
            owner: actor,
            tokenAddress,
            tokenId,
          },
        },
        create: {
          owner: actor,
          tokenAddress,
          tokenId,
          collection,
          stakedAt,
          status: "Active",
          rewardsEarned: "0",
          createdAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          status: "Active",
          stakedAt,
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "NFT_UNSTAKED": {
      const tokenAddr =
        data.token_address?.toString() || data.token_address || "";
      const tId = BigInt(data.token_id ?? 0);

      await db.stakedNFT.updateMany({
        where: {
          owner: actor,
          tokenAddress: tokenAddr,
          tokenId: tId,
        },
        data: {
          status: "Unstaked",
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "REWARDS_CLAIMED": {
      await db.stakedNFT.updateMany({
        where: { owner: actor, status: "Active" },
        data: {
          rewardsEarned: { increment: data.amount?.toString() || "0" },
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    // ── Lending event handlers ────────────────────────────────────────────────

    case "LENDING_LISTING_CANCELLED": {
      const targetListingId = BigInt(data.listing_id ?? listingId ?? 0);
      const { count } = await db.lendingListing.updateMany({
        where: { listingId: targetListingId },
        data: {
          status: "Cancelled",
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0) {
        log.warn("LENDING_LISTING_CANCELLED: lending listing not found", { listingId: targetListingId.toString(), ledgerSequence });
      }
      break;
    }

    case "POSITION_LIQUIDATED":
    case "Liquidated": {
      const posId = BigInt(data.position_id ?? listingId ?? 0);
      const liquidator = data.liquidator?.toString() || actor;
      const liquidatorBounty =
        data.liquidator_bounty?.toString() ||
        data.liquidatorBounty?.toString() ||
        "0";
      const platformFee =
        data.platform_fee?.toString() || data.platformFee?.toString() || "0";
      const lenderPayout =
        data.lender_payout?.toString() || data.lenderPayout?.toString() || "0";
      const borrowerRefund =
        data.borrower_refund?.toString() ||
        data.borrowerRefund?.toString() ||
        "0";

      const { count } = await db.lendingPosition.updateMany({
        where: { positionId: posId },
        data: {
          status: "Liquidated",
          liquidator,
          liquidatorBounty,
          platformFee,
          lenderPayout,
          borrowerRefund,
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0) {
        log.warn("POSITION_LIQUIDATED: position not found", { posId, ledgerSequence });
      }
      break;
    }

    case "BORROW": {
      // When a borrower accepts terms, create LendingPosition and mark parent LendingListing as Filled
      const positionId = BigInt(data.position_id ?? 0);
      const parentListingId = BigInt(data.listing_id ?? listingId ?? 0);
      const borrowerAddr = data.borrower?.toString() || actor;
      const collateralAmount = data.collateral_amount?.toString() || "0";

      // Fetch parent listing to get lender and NFT details
      const parentListing = await db.lendingListing.findUnique({
        where: { listingId: parentListingId },
      });

      if (!parentListing) {
        log.error("BORROW: parent listing not found", { parentListingId, ledgerSequence });
        break;
      }

      // Insert LendingPosition and update LendingListing in a single transaction
      await withTransaction(tx, async (client) => {
        await client.lendingPosition.create({
          data: {
            positionId,
            listingId: parentListingId,
            borrower: borrowerAddr,
            lender: parentListing.lender,
            nftContract: parentListing.nftContract,
            tokenId: parentListing.tokenId,
            declaredPriceUsd: parentListing.declaredPriceUsd,
            collateralCurrency: data.collateral_currency?.toString() || "",
            collateralAmount,
            interestScheduleBps: parentListing.interestScheduleBps,
            liquidationThresholdBps: parentListing.liquidationThresholdBps,
            startTime: BigInt(data.start_time ?? Date.now() / 1000),
            maxDurationSecs: BigInt(parentListing.maxDurationDays * 86400),
            status: "Active",
            createdAtLedger: ledgerSequence,
            updatedAtLedger: ledgerSequence,
          },
        });
        await client.lendingListing.update({
          where: { listingId: parentListingId },
          data: {
            status: "Filled",
            updatedAtLedger: ledgerSequence,
          },
        });
      });

      log.info("BORROW: created position, marked listing Filled", { positionId, parentListingId, ledgerSequence });
      break;
    }

    case "LENDING_COLLATERAL_ADDED":
    case "COLLATERAL_ADDED": {
      const posId = BigInt(data.position_id ?? listingId ?? 0);
      const addedAmount = data.amount?.toString() || "0";
      const newTotal = data.new_total?.toString();

      // Update collateral_amount idempotently based on ledger sequence
      const position = await db.lendingPosition.findUnique({
        where: { positionId: posId },
      });

      if (!position) {
        log.warn("COLLATERAL_ADDED: position not found", { posId, ledgerSequence });
        break;
      }

      // Only update if this ledger is newer than the last update (idempotent)
      if (ledgerSequence > position.updatedAtLedger) {
        const updatedCollateral =
          newTotal ||
          (
            BigInt(position.collateralAmount.toString()) + BigInt(addedAmount)
          ).toString();

        let healthFactor: string | undefined = undefined;
        if (data.health_factor !== undefined && data.health_factor !== null) {
          healthFactor = data.health_factor.toString();
        } else if (data.healthFactor !== undefined && data.healthFactor !== null) {
          healthFactor = data.healthFactor.toString();
        } else {
          const declaredPrice = Number(position.declaredPriceUsd);
          if (declaredPrice > 0) {
            healthFactor = (Number(updatedCollateral) / declaredPrice).toString();
          }
        }

        await withTransaction(tx, async (client) => {
          await client.lendingPosition.update({
            where: { positionId: posId },
            data: {
              collateralAmount: updatedCollateral,
              ...(healthFactor !== undefined ? { healthFactor } : {}),
              updatedAtLedger: ledgerSequence,
            },
          });
        });
        log.info("COLLATERAL_ADDED: increased position collateral", { posId, addedAmount, healthFactor, ledgerSequence });
      } else {
        log.info("COLLATERAL_ADDED: skipped stale update", { posId, ledgerSequence });
      }
      break;
    }
    case "LENDING_LISTING_CREATED": {
      const id = BigInt(data.listing_id ?? listingId ?? 0);
      const lender = data.lender?.toString() || actor;
      const nftContract =
        data.nft_contract?.toString() || data.collection?.toString() || "";
      const tokenId = BigInt(data.token_id ?? 0);
      const declaredPriceUsd = data.declared_price_usd?.toString() || "0";
      const interestScheduleBps = data.interest_schedule_bps || [];
      const maxDurationDays = Number(data.max_duration_days ?? 0);
      const minCollateralBufferBps = Number(
        data.min_collateral_buffer_bps ?? 0,
      );
      const liquidationThresholdBps = Number(
        data.liquidation_threshold_bps ?? 0,
      );

      await db.lendingListing.upsert({
        where: { listingId: id },
        create: {
          listingId: id,
          lender,
          nftContract,
          tokenId,
          declaredPriceUsd,
          interestScheduleBps,
          maxDurationDays,
          minCollateralBufferBps,
          liquidationThresholdBps,
          status: "Open",
          createdAtLedger: ledgerSequence,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          lender,
          nftContract,
          tokenId,
          declaredPriceUsd,
          interestScheduleBps,
          maxDurationDays,
          minCollateralBufferBps,
          liquidationThresholdBps,
          status: "Open",
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case "LENDING_POSITION_OPENED":
    case "POSITION_OPENED": {
      const id = BigInt(data.position_id ?? listingId ?? 0);
      const lId = BigInt(data.listing_id ?? 0);
      const borrower = data.borrower?.toString() || actor;
      const lender = data.lender?.toString() || "";
      const nftContract = data.nft_contract?.toString() || "";
      const tokenId = BigInt(data.token_id ?? 0);
      const declaredPriceUsd = data.declared_price_usd?.toString() || "0";
      const collateralCurrency = data.collateral_currency?.toString() || "";
      const collateralAmount = data.collateral_amount?.toString() || "0";
      const interestScheduleBps = data.interest_schedule_bps || [];
      const liquidationThresholdBps = Number(
        data.liquidation_threshold_bps ?? 0,
      );
      const startTime = BigInt(data.start_time ?? 0);
      const maxDurationSecs = BigInt(data.max_duration_secs ?? 0);

      // Upsert the position and mark its listing Filled atomically so a failure
      // between the two writes cannot leave them out of sync.
      await withTransaction(tx, async (client) => {
        await client.lendingPosition.upsert({
          where: { positionId: id },
          create: {
            positionId: id,
            listingId: lId,
            lender,
            borrower,
            nftContract,
            tokenId,
            declaredPriceUsd,
            collateralCurrency,
            collateralAmount,
            interestScheduleBps,
            liquidationThresholdBps,
            startTime,
            maxDurationSecs,
            status: "Active",
            createdAtLedger: ledgerSequence,
            updatedAtLedger: ledgerSequence,
          },
          update: {
            listingId: lId,
            lender,
            borrower,
            nftContract,
            tokenId,
            declaredPriceUsd,
            collateralCurrency,
            collateralAmount,
            interestScheduleBps,
            liquidationThresholdBps,
            startTime,
            maxDurationSecs,
            status: "Active",
            updatedAtLedger: ledgerSequence,
          },
        });

        if (lId > 0n) {
          await client.lendingListing.updateMany({
            where: { id: lId },
            data: { status: "Filled", updatedAtLedger: ledgerSequence },
          });
        }
      });
      break;
    }

    case "POSITION_RETURNED": {
      const posId = BigInt(data.position_id ?? listingId ?? 0);
      const platformFee =
        data.platform_fee?.toString() || data.platformFee?.toString() || "0";
      const borrowerRefund =
        data.borrower_refund?.toString() ||
        data.borrowerRefund?.toString() ||
        "0";

      await db.lendingPosition.updateMany({
        where: { positionId: posId },
        data: {
          status: "Returned",
          platformFee,
          borrowerRefund,
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }

    case 'POSITION_CLOSED': {
      const { count } = await db.lendingPosition.updateMany({
        where: { positionId: BigInt(data.position_id) },
        data: {
          status: 'Repaid',
          updatedAtLedger: ledgerSequence,
        },
      });
      if (count === 0) log.warn("POSITION_CLOSED: position not found", { positionId: data.position_id, ledgerSequence });
      break;
    }

    case 'CONFIG_UPDATED': {
      const admin = data.admin;
      const feeReceiver = data.fee_receiver ?? data.feeReceiver;
      const platformFeeBps = data.platform_fee_bps ?? data.platformFeeBps;
      const liquidatorFeeBps = data.liquidator_fee_bps ?? data.liquidatorFeeBps;
      const minBufferBps = data.min_buffer_bps ?? data.minBufferBps;
      const maxBufferBps = data.max_buffer_bps ?? data.maxBufferBps;
      const minLiqThresholdBps = data.min_liq_threshold_bps ?? data.minLiqThresholdBps;
      const maxLiqThresholdBps = data.max_liq_threshold_bps ?? data.maxLiqThresholdBps;
      const oracleAddress = data.oracle_address ?? data.oracleAddress;
      const maxPriceStalenessSecs = data.max_price_staleness_secs ?? data.maxPriceStalenessSecs;

      await db.lendingConfig.upsert({
        where: { id: 1 },
        create: {
          id: 1,
          admin: admin !== undefined && admin !== null ? String(admin) : actor,
          feeReceiver: feeReceiver !== undefined && feeReceiver !== null ? String(feeReceiver) : '',
          platformFeeBps: platformFeeBps !== undefined && platformFeeBps !== null ? Number(platformFeeBps) : 0,
          liquidatorFeeBps: liquidatorFeeBps !== undefined && liquidatorFeeBps !== null ? Number(liquidatorFeeBps) : 0,
          minBufferBps: minBufferBps !== undefined && minBufferBps !== null ? Number(minBufferBps) : 0,
          maxBufferBps: maxBufferBps !== undefined && maxBufferBps !== null ? Number(maxBufferBps) : 0,
          minLiqThresholdBps: minLiqThresholdBps !== undefined && minLiqThresholdBps !== null ? Number(minLiqThresholdBps) : 0,
          maxLiqThresholdBps: maxLiqThresholdBps !== undefined && maxLiqThresholdBps !== null ? Number(maxLiqThresholdBps) : 0,
          oracleAddress: oracleAddress !== undefined && oracleAddress !== null ? String(oracleAddress) : '',
          maxPriceStalenessSecs: maxPriceStalenessSecs !== undefined && maxPriceStalenessSecs !== null ? BigInt(maxPriceStalenessSecs) : 0n,
          updatedAtLedger: ledgerSequence,
        },
        update: {
          ...(admin !== undefined && admin !== null ? { admin: String(admin) } : {}),
          ...(feeReceiver !== undefined && feeReceiver !== null ? { feeReceiver: String(feeReceiver) } : {}),
          ...(platformFeeBps !== undefined && platformFeeBps !== null ? { platformFeeBps: Number(platformFeeBps) } : {}),
          ...(liquidatorFeeBps !== undefined && liquidatorFeeBps !== null ? { liquidatorFeeBps: Number(liquidatorFeeBps) } : {}),
          ...(minBufferBps !== undefined && minBufferBps !== null ? { minBufferBps: Number(minBufferBps) } : {}),
          ...(maxBufferBps !== undefined && maxBufferBps !== null ? { maxBufferBps: Number(maxBufferBps) } : {}),
          ...(minLiqThresholdBps !== undefined && minLiqThresholdBps !== null ? { minLiqThresholdBps: Number(minLiqThresholdBps) } : {}),
          ...(maxLiqThresholdBps !== undefined && maxLiqThresholdBps !== null ? { maxLiqThresholdBps: Number(maxLiqThresholdBps) } : {}),
          ...(oracleAddress !== undefined && oracleAddress !== null ? { oracleAddress: String(oracleAddress) } : {}),
          ...(maxPriceStalenessSecs !== undefined && maxPriceStalenessSecs !== null ? { maxPriceStalenessSecs: BigInt(maxPriceStalenessSecs) } : {}),
          updatedAtLedger: ledgerSequence,
        },
      });
      break;
    }
  }

  // Broadcast to any connected SSE clients after the DB write is complete.
  if (!tx) emitSSEEvent(event);
}
