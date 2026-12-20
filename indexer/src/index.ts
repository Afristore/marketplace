import express from 'express';
import cors from 'cors';
import dotenv from 'dotenv';
import routes from './api/routes.js';
import { startPolling } from './poller.js';
import { rateLimiter } from './api/rate-limit-middleware.js';
import { metricsMiddleware, handleMetrics } from './metrics.js';
import { logger } from './logger.js';

dotenv.config();

const app = express();
const PORT = process.env.PORT || 4000;

// Trust the first proxy in front of the app (e.g., Render, Heroku, AWS ELB).
// This is required for express-rate-limit to use the X-Forwarded-For header
// and correctly identify client IPs.
app.set('trust proxy', 1);

app.use(cors({
    origin: process.env.NODE_ENV === 'production'
        ? (process.env.CORS_ORIGIN || '').split(',').map(o => o.trim()).filter(Boolean)
        : true,
    credentials: true,
}));
app.use(express.json());

// Track response time metrics for all routes
app.use(metricsMiddleware);

// Expose /metrics for Prometheus scrapers (bypass global rate limit)
app.get('/metrics', handleMetrics);

// Apply rate limiting to all other routes
app.use(rateLimiter);

// API Routes (mounted under /api)
app.use('/api', routes);

// Health check
app.get('/health', (req: express.Request, res: express.Response) => {
    res.json({ status: 'ok' });
});

// Start the server
app.listen(PORT, () => {
    logger.info('Indexer API listening', { url: `http://localhost:${PORT}` });

    // Start the background polling loop
    startPolling().catch((err) => {
        logger.error('Fatal error in poller', { err });
        process.exit(1);
    });
});
