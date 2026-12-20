// ─────────────────────────────────────────────────────────────
// lib/indexer-url.ts — URLs for the Afristore indexer HTTP API
// ─────────────────────────────────────────────────────────────

import { config } from "./config";

/**
 * Path prefix the indexer mounts its HTTP routes under (`app.use("/api", routes)`
 * in `indexer/src/index.ts`). Only `/health` and `/metrics` live outside it.
 */
export const INDEXER_API_PREFIX = "/api";

/**
 * Builds the full URL of an indexer API route from its path, for example
 * `/listings?limit=10` or `/wallets/G…/events`. The path must start with "/".
 *
 * Every request to the indexer's HTTP API goes through this helper, so the
 * `/api` prefix cannot be left out. `config.indexerUrl` is the bare origin
 * (`NEXT_PUBLIC_INDEXER_URL`, e.g. `http://localhost:4000`), without `/api`.
 */
export function indexerApiUrl(path: string): string {
  if (!path.startsWith("/")) {
    throw new Error(`indexerApiUrl: path must start with "/" (got "${path}")`);
  }
  return `${config.indexerUrl}${INDEXER_API_PREFIX}${path}`;
}
