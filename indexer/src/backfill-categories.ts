import dotenv from 'dotenv';
import prisma from './db.js';
import { resolveListingMetadata, type ResolvedListingMetadata } from './ipfs.js';
import { logger } from './logger.js';

dotenv.config();

const log = logger.child({ component: 'backfill-categories' });

/**
 * Retry a database operation with exponential backoff for transient failures.
 */
async function withRetry<T>(
    operation: () => Promise<T>,
    maxRetries = 3,
    baseDelayMs = 1000
): Promise<T> {
    let lastError: Error;
    for (let attempt = 0; attempt <= maxRetries; attempt++) {
        try {
            return await operation();
        } catch (error) {
            lastError = error instanceof Error ? error : new Error(String(error));
            if (attempt === maxRetries) break;

            // Check if error is transient (connection issues, timeouts)
            const isTransient =
                lastError.message.includes('connection') ||
                lastError.message.includes('timeout') ||
                lastError.message.includes('ECONNREFUSED') ||
                lastError.message.includes('ECONNRESET');

            if (!isTransient) throw lastError;

            const delay = baseDelayMs * Math.pow(2, attempt);
            log.warn('Category backfill: retrying operation', {
                attempt: attempt + 1,
                delayMs: delay,
                error: lastError.message,
            });
            await new Promise((resolve) => setTimeout(resolve, delay));
        }
    }
    throw lastError!;
}

/**
 * Backfill the denormalized metadata columns (category, title, description,
 * artistName) on listings created before they existed. Resolves each distinct metadata CID once (cached
 * in-memory) and updates every listing that shares it. Best-effort — listings
 * whose metadata cannot be resolved keep `category = null`.
 */
export async function runCategoryBackfill() {
    const BATCH_SIZE = 200;

    let rows;
    try {
        rows = await withRetry(() =>
            prisma.listing.findMany({
                where: { OR: [{ category: null }, { title: null }] },
                select: { listingId: true, metadataCid: true },
                orderBy: { listingId: 'asc' },
            })
        );
    } catch (error) {
        log.error('Category backfill: failed to fetch listings', { err: error });
        throw error;
    }

    log.info('Category backfill: found candidates', { count: rows.length });

    const metaByCid = new Map<string, ResolvedListingMetadata | null>();
    let updated = 0;
    let failed = 0;

    for (let i = 0; i < rows.length; i += BATCH_SIZE) {
        const batch = rows.slice(i, i + BATCH_SIZE);
        const pending: { listingId: (typeof rows)[number]['listingId']; data: ResolvedListingMetadata }[] = [];

        // Resolve metadata first (network I/O) so the DB transaction below stays short.
        for (const row of batch) {
            const cid = row.metadataCid;
            if (!cid) continue;

            try {
                let meta = metaByCid.get(cid);
                if (meta === undefined) {
                    meta = await resolveListingMetadata(cid);
                    metaByCid.set(cid, meta);
                }

                if (!meta || !(meta.category || meta.title || meta.description || meta.artistName)) {
                    failed++;
                    continue;
                }

                pending.push({ listingId: row.listingId, data: meta });
            } catch (error) {
                log.error('Category backfill: failed to resolve listing category', {
                    listingId: row.listingId,
                    err: error,
                });
                failed++;
            }
        }

        // Apply the whole batch atomically: either every listing in the batch gets
        // its category or none do, so a mid-batch failure never leaves a partial
        // write. Unwritten rows keep `category = null` and are retried on re-run.
        if (pending.length > 0) {
            try {
                await withRetry(() =>
                    prisma.$transaction(
                        pending.map(({ listingId, data }) =>
                            prisma.listing.update({
                                where: { listingId },
                                data,
                            })
                        )
                    )
                );
                updated += pending.length;
            } catch (error) {
                log.error('Category backfill: batch update rolled back', {
                    batchStart: i,
                    batchSize: pending.length,
                    err: error,
                });
                failed += pending.length;
            }
        }

        log.info('Category backfill: batch progress', {
            processed: Math.min(i + BATCH_SIZE, rows.length),
            updated,
            failed,
        });
    }

    log.info('Category backfill complete', {
        candidates: rows.length,
        updated,
        unresolved: failed,
        distinctCids: metaByCid.size,
    });
}

if (process.argv[1] && process.argv[1].includes('backfill-categories')) {
    runCategoryBackfill().catch((err) => {
        log.error('Category backfill failed', { err });
        process.exit(1);
    });
}