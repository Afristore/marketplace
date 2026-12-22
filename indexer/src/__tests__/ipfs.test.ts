/**
 * src/ipfs.ts — best-effort IPFS metadata resolution used while indexing (#1491).
 * Every resolver must return null (never throw) when metadata is unavailable.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mockGet = vi.hoisted(() => vi.fn());
vi.mock('axios', () => ({ default: { get: mockGet } }));

type IpfsModule = typeof import('../ipfs');

/** IPFS_GATEWAY is read when the module loads, so import it per test. */
async function loadIpfs(gateway?: string): Promise<IpfsModule> {
    if (gateway === undefined) delete process.env.IPFS_GATEWAY;
    else process.env.IPFS_GATEWAY = gateway;
    vi.resetModules();
    return import('../ipfs');
}

const savedGateway = process.env.IPFS_GATEWAY;
let warn: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
    mockGet.mockReset();
    warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
});

afterEach(() => {
    warn.mockRestore();
    if (savedGateway === undefined) delete process.env.IPFS_GATEWAY;
    else process.env.IPFS_GATEWAY = savedGateway;
});

describe('gateway URL', () => {
    it('defaults to the Pinata gateway with a 5 second timeout', async () => {
        const { resolveMetadataJson } = await loadIpfs();
        mockGet.mockResolvedValue({ data: {} });

        await resolveMetadataJson('QmCid');

        expect(mockGet).toHaveBeenCalledWith('https://gateway.pinata.cloud/ipfs/QmCid', {
            timeout: 5_000,
        });
    });

    it('uses IPFS_GATEWAY without its trailing slash', async () => {
        const { resolveMetadataJson } = await loadIpfs('https://ipfs.example/');
        mockGet.mockResolvedValue({ data: {} });

        await resolveMetadataJson('QmCid');

        expect(mockGet).toHaveBeenCalledWith('https://ipfs.example/ipfs/QmCid', expect.anything());
    });

    it.each([
        ['ipfs://QmCid', 'QmCid'],
        ['QmCid/', 'QmCid'],
        ['ipfs://QmCid/', 'QmCid'],
        ['QmDir/metadata.json', 'QmDir/metadata.json'],
    ])('normalises the CID %s to %s for every resolver', async (cid, clean) => {
        const ipfs = await loadIpfs();
        mockGet.mockResolvedValue({ data: { category: 'Art' } });

        await ipfs.resolveListingMetadata(cid);
        await ipfs.resolveMetadataCategory(cid);
        await ipfs.resolveMetadataJson(cid);

        const expected = `https://gateway.pinata.cloud/ipfs/${clean}`;
        expect(mockGet.mock.calls.map((call) => call[0])).toEqual([expected, expected, expected]);
    });
});

describe('missing CIDs', () => {
    it.each([undefined, null, '', 'ipfs://', '/'])(
        'returns null for %p without calling the gateway',
        async (cid) => {
            const ipfs = await loadIpfs();

            expect(await ipfs.resolveListingMetadata(cid)).toBeNull();
            expect(await ipfs.resolveMetadataCategory(cid)).toBeNull();
            expect(await ipfs.resolveMetadataJson(cid)).toBeNull();
            expect(mockGet).not.toHaveBeenCalled();
        },
    );
});

describe('resolveListingMetadata', () => {
    it('extracts and trims the searchable fields', async () => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockResolvedValue({
            data: {
                category: '  Sculpture ',
                title: ' Benin Bronze ',
                description: 'Cast bronze head',
                artist_name: ' Ada ',
            },
        });

        expect(await resolveListingMetadata('QmCid')).toEqual({
            category: 'Sculpture',
            title: 'Benin Bronze',
            description: 'Cast bronze head',
            artistName: 'Ada',
        });
    });

    it('falls back from title to name', async () => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockResolvedValue({ data: { title: '   ', name: 'Savanna Mask' } });

        expect((await resolveListingMetadata('QmCid'))?.title).toBe('Savanna Mask');
    });

    it.each([
        [{ artist_name: 'A', artistName: 'B', artist: 'C', attributes: { artist: 'D' } }, 'A'],
        [{ artistName: 'B', artist: 'C', attributes: { artist: 'D' } }, 'B'],
        [{ artist: 'C', attributes: { artist: 'D' } }, 'C'],
        [{ attributes: { artist: 'D' } }, 'D'],
        [{ artist: 42, attributes: {} }, null],
    ])('resolves the artist name from %j as %p', async (data, expected) => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockResolvedValue({ data });

        expect((await resolveListingMetadata('QmCid'))?.artistName).toBe(expected);
    });

    it('returns null fields for absent, blank or non-string values', async () => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockResolvedValue({ data: { category: 7, title: '', description: { en: 'x' } } });

        expect(await resolveListingMetadata('QmCid')).toEqual({
            category: null,
            title: null,
            description: null,
            artistName: null,
        });
    });

    it('treats an empty gateway body as metadata with no fields', async () => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockResolvedValue({ data: null });

        expect(await resolveListingMetadata('QmCid')).toEqual({
            category: null,
            title: null,
            description: null,
            artistName: null,
        });
    });

    it('returns null and warns when the gateway fails', async () => {
        const { resolveListingMetadata } = await loadIpfs();
        mockGet.mockRejectedValue(new Error('timeout of 5000ms exceeded'));

        expect(await resolveListingMetadata('ipfs://QmCid')).toBeNull();
        expect(warn).toHaveBeenCalledWith(
            '[ipfs] Failed to resolve metadata for CID QmCid:',
            'timeout of 5000ms exceeded',
        );
    });
});

describe('resolveMetadataCategory', () => {
    it('returns the trimmed category', async () => {
        const { resolveMetadataCategory } = await loadIpfs();
        mockGet.mockResolvedValue({ data: { category: ' Textiles ' } });

        expect(await resolveMetadataCategory('QmCid')).toBe('Textiles');
    });

    it.each([[{}], [{ category: '  ' }], [{ category: 3 }], [undefined]])(
        'returns null when the metadata has no usable category (%j)',
        async (data) => {
            const { resolveMetadataCategory } = await loadIpfs();
            mockGet.mockResolvedValue({ data });

            expect(await resolveMetadataCategory('QmCid')).toBeNull();
        },
    );

    it('returns null and warns when the gateway fails', async () => {
        const { resolveMetadataCategory } = await loadIpfs();
        mockGet.mockRejectedValue('gateway down');

        expect(await resolveMetadataCategory('QmCid')).toBeNull();
        expect(warn).toHaveBeenCalledWith(
            '[ipfs] Failed to resolve category for CID QmCid:',
            'gateway down',
        );
    });
});

describe('resolveMetadataJson', () => {
    it('returns the metadata object as served', async () => {
        const { resolveMetadataJson } = await loadIpfs();
        const metadata = { title: 'Mask', image: 'ipfs://QmImage', attributes: [{ trait: 'x' }] };
        mockGet.mockResolvedValue({ data: metadata });

        expect(await resolveMetadataJson('QmCid')).toEqual(metadata);
    });

    it.each([[['not', 'an', 'object']], ['<html>gateway error</html>'], [null], [42]])(
        'returns null when the gateway does not serve a JSON object (%j)',
        async (data) => {
            const { resolveMetadataJson } = await loadIpfs();
            mockGet.mockResolvedValue({ data });

            expect(await resolveMetadataJson('QmCid')).toBeNull();
        },
    );

    it('returns null and warns when the gateway fails', async () => {
        const { resolveMetadataJson } = await loadIpfs();
        mockGet.mockRejectedValue(new Error('Request failed with status code 504'));

        expect(await resolveMetadataJson('QmCid')).toBeNull();
        expect(warn).toHaveBeenCalledWith(
            '[ipfs] Failed to resolve metadata for CID QmCid:',
            'Request failed with status code 504',
        );
    });
});
