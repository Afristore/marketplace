/**
 * src/index.ts — the indexer's HTTP entry point (#1491).
 *
 * `index.ts` builds the Express app and starts listening as a side effect of
 * being imported. These tests stub `app.listen` so no port is opened, capture
 * the configured app, and drive it with supertest.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import express, { Router } from 'express';
import type { Express } from 'express';
import request from 'supertest';
import client from 'prom-client';

const mockStartPolling = vi.hoisted(() => vi.fn());
const mockLogger = vi.hoisted(() => ({
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
    child: vi.fn(),
}));

vi.mock('dotenv', () => ({ default: { config: vi.fn() } }));
vi.mock('../poller.js', () => ({ startPolling: mockStartPolling }));
vi.mock('../logger.js', () => ({ logger: mockLogger }));
// A stand-in API router: index.ts only decides where it is mounted.
vi.mock('../api/routes.js', () => {
    const router = Router();
    router.get('/listings', (_req, res) => {
        res.json({ listings: [] });
    });
    return { default: router };
});

type ListenCall = { app: Express; port: unknown };

const ENV_KEYS = ['PORT', 'NODE_ENV', 'CORS_ORIGIN'] as const;
const savedEnv: Partial<Record<(typeof ENV_KEYS)[number], string | undefined>> = {};

let listenCalls: ListenCall[];

/** Imports index.ts afresh and returns the app it started. */
async function bootIndexer(env: Partial<Record<(typeof ENV_KEYS)[number], string>> = {}) {
    for (const key of ENV_KEYS) {
        if (env[key] === undefined) delete process.env[key];
        else process.env[key] = env[key];
    }
    vi.resetModules();
    // metrics.ts registers on prom-client's global registry at import time.
    client.register.clear();
    await import('../index');
    expect(listenCalls).toHaveLength(1);
    return listenCalls[0];
}

beforeEach(() => {
    for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
    listenCalls = [];
    mockStartPolling.mockReset().mockResolvedValue(undefined);
    Object.values(mockLogger).forEach((fn) => fn.mockReset());
    vi.spyOn(express.application, 'listen').mockImplementation(function (
        this: Express,
        ...args: unknown[]
    ) {
        listenCalls.push({ app: this, port: args[0] });
        const onListening = args.find((arg) => typeof arg === 'function') as
            | (() => void)
            | undefined;
        onListening?.();
        return { close: vi.fn() } as never;
    });
});

afterEach(() => {
    vi.restoreAllMocks();
    for (const key of ENV_KEYS) {
        if (savedEnv[key] === undefined) delete process.env[key];
        else process.env[key] = savedEnv[key];
    }
});

describe('server start-up', () => {
    it('listens on port 4000 by default and starts the poller', async () => {
        const { port } = await bootIndexer();

        expect(port).toBe(4000);
        expect(mockStartPolling).toHaveBeenCalledTimes(1);
        expect(mockLogger.info).toHaveBeenCalledWith('Indexer API listening', {
            url: 'http://localhost:4000',
        });
    });

    it('listens on PORT when it is set', async () => {
        const { port } = await bootIndexer({ PORT: '5123' });

        expect(port).toBe('5123');
        expect(mockLogger.info).toHaveBeenCalledWith('Indexer API listening', {
            url: 'http://localhost:5123',
        });
    });

    it('logs and exits with status 1 when the poller fails fatally', async () => {
        const exit = vi.spyOn(process, 'exit').mockImplementation((() => undefined) as never);
        const failure = new Error('RPC unreachable');
        mockStartPolling.mockRejectedValue(failure);

        await bootIndexer();

        await vi.waitFor(() => expect(exit).toHaveBeenCalledWith(1));
        expect(mockLogger.error).toHaveBeenCalledWith('Fatal error in poller', { err: failure });
    });
});

describe('routing', () => {
    it('mounts the API router under /api only', async () => {
        const { app } = await bootIndexer();

        const mounted = await request(app).get('/api/listings');
        expect(mounted.status).toBe(200);
        expect(mounted.body).toEqual({ listings: [] });

        // Requests without the prefix are not routed (see the frontend's #1492).
        expect((await request(app).get('/listings')).status).toBe(404);
    });

    it('serves /health outside /api', async () => {
        const { app } = await bootIndexer();

        const res = await request(app).get('/health');

        expect(res.status).toBe(200);
        expect(res.body).toEqual({ status: 'ok' });
    });

    it('serves Prometheus metrics at /metrics', async () => {
        const { app } = await bootIndexer();

        const res = await request(app).get('/metrics');

        expect(res.status).toBe(200);
        expect(res.headers['content-type']).toMatch(/text\/plain/);
    });

    it('parses JSON request bodies', async () => {
        const { app } = await bootIndexer();
        app.post('/api/echo', (req, res) => {
            res.json(req.body);
        });

        const res = await request(app).post('/api/echo').send({ ping: 'pong' });

        expect(res.body).toEqual({ ping: 'pong' });
    });
});

describe('rate limiting', () => {
    it('applies the global limiter to /api routes', async () => {
        const { app } = await bootIndexer();

        const res = await request(app).get('/api/listings');

        expect(res.headers['ratelimit-limit']).toBe('100');
    });

    it('does not rate-limit /metrics or /health', async () => {
        const { app } = await bootIndexer();

        const metrics = await request(app).get('/metrics');
        const health = await request(app).get('/health');

        expect(metrics.headers['ratelimit-limit']).toBeUndefined();
        expect(health.headers['ratelimit-limit']).toBeUndefined();
    });
});

describe('CORS', () => {
    it('reflects any origin outside production', async () => {
        const { app } = await bootIndexer({ NODE_ENV: 'development' });

        const res = await request(app).get('/health').set('Origin', 'https://anywhere.example');

        expect(res.headers['access-control-allow-origin']).toBe('https://anywhere.example');
        expect(res.headers['access-control-allow-credentials']).toBe('true');
    });

    it('only allows the CORS_ORIGIN list in production', async () => {
        const { app } = await bootIndexer({
            NODE_ENV: 'production',
            CORS_ORIGIN: 'https://afristore.example, https://staging.afristore.example',
        });

        const allowed = await request(app)
            .get('/health')
            .set('Origin', 'https://staging.afristore.example');
        const blocked = await request(app).get('/health').set('Origin', 'https://evil.example');

        expect(allowed.headers['access-control-allow-origin']).toBe(
            'https://staging.afristore.example',
        );
        expect(blocked.headers['access-control-allow-origin']).toBeUndefined();
    });

    it('allows no cross-origin requests in production when CORS_ORIGIN is unset', async () => {
        const { app } = await bootIndexer({ NODE_ENV: 'production' });

        const res = await request(app).get('/health').set('Origin', 'https://afristore.example');

        expect(res.headers['access-control-allow-origin']).toBeUndefined();
    });
});
