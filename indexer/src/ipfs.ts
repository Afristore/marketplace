import axios from 'axios';

/**
 * IPFS gateway used to resolve metadata JSON during indexing.
 * Override with IPFS_GATEWAY (defaults to the Pinata public gateway).
 */
const IPFS_GATEWAY = (
    process.env.IPFS_GATEWAY || 'https://gateway.pinata.cloud'
).replace(/\/$/, '');

const IPFS_TIMEOUT_MS = 5_000;

/** Searchable fields denormalized from an artwork's IPFS metadata JSON. */
export interface ResolvedListingMetadata {
    category: string | null;
    title: string | null;
    description: string | null;
    artistName: string | null;
}

function cleanString(value: unknown): string | null {
    return typeof value === 'string' && value.trim() ? value.trim() : null;
}

function cleanCidOf(cid?: string | null): string {
    return cid ? String(cid).replace(/^ipfs:\/\//, '').replace(/\/$/, '') : '';
}

/**
 * Best-effort resolution of the searchable metadata fields (category, title,
 * description, artist display name) from an artwork's IPFS metadata. Returns
 * `null` when the CID is missing or the metadata cannot be fetched; individual
 * fields are `null` when absent. Never throws, so it can't fail the index path.
 */
export async function resolveListingMetadata(
    cid?: string | null,
): Promise<ResolvedListingMetadata | null> {
    const cleanCid = cleanCidOf(cid);
    if (!cleanCid) return null;

    try {
        const res = await axios.get<Record<string, unknown>>(
            `${IPFS_GATEWAY}/ipfs/${cleanCid}`,
            { timeout: IPFS_TIMEOUT_MS },
        );
        const data = res.data ?? {};
        const attrs = (data.attributes ?? {}) as Record<string, unknown>;
        return {
            category: cleanString(data.category),
            title: cleanString(data.title) ?? cleanString(data.name),
            description: cleanString(data.description),
            artistName:
                cleanString(data.artist_name) ??
                cleanString(data.artistName) ??
                cleanString(data.artist) ??
                cleanString(attrs.artist),
        };
    } catch (err) {
        console.warn(
            `[ipfs] Failed to resolve metadata for CID ${cleanCid}:`,
            err instanceof Error ? err.message : err,
        );
        return null;
    }
}

/**
 * Best-effort resolution of the art category from an artwork's IPFS metadata.
 * Returns `null` when the CID is missing, the metadata cannot be fetched, or
 * the metadata has no usable `category` field — callers must treat this as
 * "category unknown" and never fail the surrounding index/update path.
 */
export async function resolveMetadataCategory(cid?: string | null): Promise<string | null> {
    if (!cid) return null;
    const cleanCid = String(cid).replace(/^ipfs:\/\//, '').replace(/\/$/, '');
    if (!cleanCid) return null;

    try {
        const res = await axios.get<{ category?: unknown }>(
            `${IPFS_GATEWAY}/ipfs/${cleanCid}`,
            { timeout: IPFS_TIMEOUT_MS },
        );
        const category = res.data?.category;
        if (typeof category === 'string' && category.trim()) {
            return category.trim();
        }
    } catch (err) {
        console.warn(
            `[ipfs] Failed to resolve category for CID ${cleanCid}:`,
            err instanceof Error ? err.message : err,
        );
    }
    return null;
}

/**
 * Best-effort fetch of an artwork's raw IPFS metadata JSON. Returns `null`
 * when the CID is missing or the gateway can't serve a JSON object.
 */
export async function resolveMetadataJson(
    cid?: string | null,
): Promise<Record<string, unknown> | null> {
    const cleanCid = cleanCidOf(cid);
    if (!cleanCid) return null;

    try {
        const res = await axios.get<unknown>(`${IPFS_GATEWAY}/ipfs/${cleanCid}`, {
            timeout: IPFS_TIMEOUT_MS,
        });
        const data = res.data;
        return data && typeof data === 'object' && !Array.isArray(data)
            ? (data as Record<string, unknown>)
            : null;
    } catch (err) {
        console.warn(
            `[ipfs] Failed to resolve metadata for CID ${cleanCid}:`,
            err instanceof Error ? err.message : err,
        );
        return null;
    }
}
