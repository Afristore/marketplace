// ─────────────────────────────────────────────────────────────
// app/lending/borrow/page.tsx — NFT lending borrow marketplace (#727)
// ─────────────────────────────────────────────────────────────

"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { LendingProvider, useLendingContext } from "@/context/LendingContext";
import {
  useActiveListings,
  type IndexedLendingListing,
} from "@/hooks/useActiveListings";
import { useLendingStats } from "@/hooks/useLendingStats";
import { useBorrowTransaction } from "@/hooks/useBorrowTransaction";
import { useSupportedTokens } from "@/hooks/useSupportedTokens";
import { useWallet } from "@/hooks/useWallet";
import { GuardButton } from "@/components/WalletGuard";
import type { TokenConfig } from "@/config/tokens";
import { getCollections, type IndexerCollectionRow } from "@/lib/indexer";

function parseTokenAmount(value: string, decimals: number): bigint | null {
  const trimmed = value.trim();
  if (!/^(?:\d+\.?\d*|\.\d+)$/.test(trimmed)) return null;

  const [whole = "0", fraction = ""] = trimmed.split(".");
  if (fraction.length > decimals) return null;

  const scale = 10n ** BigInt(decimals);
  const fractionalUnits = fraction.padEnd(decimals, "0");

  return (
    BigInt(whole || "0") * scale +
    BigInt(fractionalUnits || "0")
  );
}

// ── Stats banner ───────────────────────────────────────────────

function StatsBanner() {
  const { stats, isLoading } = useLendingStats();

  const fmt = (n: number) =>
    n >= 1_000_000
      ? `${(n / 1_000_000).toFixed(2)}M XLM`
      : n >= 1_000
        ? `${(n / 1_000).toFixed(1)}K XLM`
        : `${n} XLM`;

  return (
    <div className="lending-stats-banner">
      <div className="stat-item">
        <span className="stat-label">TVL</span>
        <span className="stat-value">
          {isLoading ? "—" : fmt(stats?.tvl ?? 0)}
        </span>
      </div>
      <div className="stat-item">
        <span className="stat-label">24h Volume</span>
        <span className="stat-value">
          {isLoading ? "—" : fmt(stats?.volume24h ?? 0)}
        </span>
      </div>
      <div className="stat-item">
        <span className="stat-label">Active Loans</span>
        <span className="stat-value">
          {isLoading ? "—" : (stats?.activeLoans ?? 0).toLocaleString()}
        </span>
      </div>
    </div>
  );
}

// ── Filters ────────────────────────────────────────────────────

interface FilterOption {
  /** Value sent to the indexer: a `C…` contract address, or null for "All". */
  value: string | null;
  label: string;
  /** Full address, shown as a tooltip when the label is a display name. */
  title?: string;
}

const ALL_OPTION: FilterOption = { value: null, label: "All" };

function shortAddress(address: string): string {
  return address.length > 12
    ? `${address.slice(0, 4)}…${address.slice(-4)}`
    : address;
}

/** A collection's display name; the indexer may not know its name yet. */
function collectionLabel(collection: IndexerCollectionRow): string {
  return (
    collection.name?.trim() ||
    collection.symbol?.trim() ||
    shortAddress(collection.contractAddress)
  );
}

/**
 * Collections indexed by the indexer, as filter options keyed by contract
 * address — the value `GET /api/lending/listings?collection=` matches against
 * a listing's `nftContract`.
 */
function useCollectionOptions(): FilterOption[] {
  const [collections, setCollections] = useState<IndexerCollectionRow[]>([]);

  useEffect(() => {
    let active = true;
    // getCollections never throws: on failure it resolves to no collections,
    // and the filter falls back to "All" only.
    void getCollections().then(({ collections: rows }) => {
      if (active) setCollections(rows);
    });
    return () => {
      active = false;
    };
  }, []);

  return useMemo(
    () => [
      ALL_OPTION,
      ...collections.map((collection) => ({
        value: collection.contractAddress,
        label: collectionLabel(collection),
        title: collection.contractAddress,
      })),
    ],
    [collections],
  );
}

function FilterPills({
  label,
  options,
  selected,
  onSelect,
}: {
  label: string;
  options: FilterOption[];
  selected: string | null;
  onSelect: (value: string | null) => void;
}) {
  return (
    <div className="filter-group space-y-2" role="group" aria-label={label}>
      <span className="filter-label block text-xs font-bold uppercase tracking-wider text-white/70">
        {label}
      </span>
      <div className="filter-pills flex flex-wrap gap-2">
        {options.map((option) => {
          const active = selected === option.value;
          return (
            <button
              key={option.value ?? "all"}
              type="button"
              aria-pressed={active}
              title={option.title}
              className={`filter-pill max-w-[14rem] truncate rounded-full border px-3 py-1.5 text-sm font-semibold transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                active
                  ? "active border-brand-500 bg-brand-500 text-white"
                  : "border-white/20 text-white/80 hover:bg-white/10"
              }`}
              onClick={() => onSelect(option.value)}
            >
              {option.label}
            </button>
          );
        })}
      </div>
    </div>
  );
}

function FilterBar({ tokens }: { tokens: TokenConfig[] }) {
  const { filters, setFilter, resetFilters } = useLendingContext();
  const collectionOptions = useCollectionOptions();
  const tokenOptions = useMemo<FilterOption[]>(
    () => [
      ALL_OPTION,
      ...tokens.map((token) => ({
        value: token.address,
        label: token.symbol,
        title: token.address,
      })),
    ],
    [tokens],
  );

  const hasFilters = filters.collection !== null || filters.tokenType !== null;

  return (
    <div className="lending-filter-bar my-6 flex flex-col gap-4 sm:flex-row sm:flex-wrap sm:items-end sm:gap-8">
      <FilterPills
        label="Collection"
        options={collectionOptions}
        selected={filters.collection}
        onSelect={(collection) => setFilter({ collection })}
      />
      <FilterPills
        label="Token Type"
        options={tokenOptions}
        selected={filters.tokenType}
        onSelect={(tokenType) => setFilter({ tokenType })}
      />

      {hasFilters && (
        <button
          type="button"
          className="filter-reset self-start text-sm font-semibold text-white/80 underline underline-offset-4 hover:text-white sm:self-end"
          onClick={resetFilters}
        >
          Clear filters
        </button>
      )}
    </div>
  );
}

// ── Listings grid ──────────────────────────────────────────────

const PAGE_SIZE = 20;

function BorrowListingsGrid({ tokens }: { tokens: TokenConfig[] }) {
  const { filters } = useLendingContext();
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState("");
  const [selected, setSelected] = useState<IndexedLendingListing | null>(null);
  const [collateralCurrency, setCollateralCurrency] = useState("");
  const [collateralAmount, setCollateralAmount] = useState("");
  const dialogRef = useRef<HTMLDialogElement>(null);

  const { publicKey } = useWallet();
  const { borrow, isBorrowing } = useBorrowTransaction(publicKey);

  useEffect(() => {
    if (selected) dialogRef.current?.showModal();
  }, [selected]);

  const { listings, total, isLoading, error, refresh } = useActiveListings({
    page,
    limit: PAGE_SIZE,
    collection: filters.collection,
    currency: filters.tokenType,
  });

  const totalPages = total != null ? Math.ceil(total / PAGE_SIZE) : null;
  const listingName = (listing: IndexedLendingListing) =>
    listing.name || `NFT #${listing.tokenId}`;
  const visibleListings = listings.filter((listing) =>
    listingName(listing).toLowerCase().includes(search.trim().toLowerCase()),
  );

  const selectedToken = tokens.find(
    (token) => token.address === collateralCurrency,
  );
  const collateralAmountInBaseUnits = selectedToken
    ? parseTokenAmount(collateralAmount, selectedToken.decimals)
    : null;
  const minimumCollateralValueUsd = selected
    ? (Number(selected.declaredPriceUsd) / 1e7) *
      (1 + selected.minCollateralBufferBps / 10_000)
    : null;

  const openLoanDetails = (listing: IndexedLendingListing) => {
    setSelected(listing);
    setCollateralAmount("");
    // Start from the token the borrower filtered by, if any.
    const preferred = filters.tokenType;
    setCollateralCurrency((current) =>
      preferred && tokens.some((token) => token.address === preferred)
        ? preferred
        : tokens.some((token) => token.address === current)
          ? current
          : (tokens[0]?.address ?? ""),
    );
  };

  const executeBorrow = async () => {
    if (!selected || !selectedToken || collateralAmountInBaseUnits === null) {
      return;
    }

    const positionId = await borrow({
      listingId: BigInt(selected.listingId),
      collateralCurrency: selectedToken.address,
      collateralAmount: collateralAmountInBaseUnits,
    });

    if (positionId !== null) {
      dialogRef.current?.close();
    }
  };

  if (isLoading) {
    return (
      <div
        className="listings-loading"
        role="status"
        aria-label="Loading lending offers"
      >
        {Array.from({ length: 8 }).map((_, i) => (
          <div key={i} className="listing-skeleton" />
        ))}
      </div>
    );
  }

  if (error) {
    return (
      <div className="listings-error" role="alert">
        <p>{error}</p>
        <button onClick={refresh}>Retry</button>
      </div>
    );
  }

  if (listings.length === 0) {
    return (
      <div className="listings-empty">
        <p>No active lending offers found.</p>
        {(filters.collection || filters.tokenType) && (
          <p>Try adjusting your filters.</p>
        )}
      </div>
    );
  }

  return (
    <>
      <label htmlFor="borrow-search" className="block mb-2">
        Search listings by name
      </label>
      <input
        id="borrow-search"
        type="search"
        value={search}
        onChange={(event) => setSearch(event.target.value)}
        placeholder="Search this page’s lending offers"
        className="w-full mb-6 rounded-xl border border-white/20 bg-midnight-900 px-4 py-3 text-white placeholder:text-white/70"
      />
      {visibleListings.length === 0 && (
        <p role="status">No lending offers match your search.</p>
      )}
      <div className="listings-grid grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
        {visibleListings.map((listing) => (
          <article
            key={listing.listingId}
            className="listing-card rounded-2xl border border-white/10 bg-midnight-900 p-5"
          >
            <div className="listing-card-header flex items-center justify-between gap-3 mb-4">
              <h2 className="listing-token-id font-semibold">
                {listingName(listing)}
              </h2>
              <span
                className={`listing-status ${String(listing.status).toLowerCase()}`}
              >
                {String(listing.status)}
              </span>
            </div>
            <div className="listing-card-body">
              <p className="listing-price">
                ${Number(listing.declaredPriceUsd) / 1e7}
              </p>
              <p className="listing-seller">
                {listing.lender.slice(0, 6)}…{listing.lender.slice(-4)}
              </p>
              <GuardButton
                type="button"
                onAction={() => openLoanDetails(listing)}
                aria-label={`View loan details for ${listingName(listing)}`}
                className="mt-3 rounded-xl bg-brand-500 px-4 py-2 text-white hover:bg-brand-600"
              >
                View loan details
              </GuardButton>
            </div>
          </article>
        ))}
      </div>

      {totalPages != null && totalPages > 1 && (
        <div className="pagination flex items-center justify-center gap-5 mt-6">
          <button
            disabled={page === 0}
            onClick={() => setPage((p) => Math.max(0, p - 1))}
          >
            ← Prev
          </button>
          <span>
            Page {page + 1} / {totalPages}
          </span>
          <button
            disabled={page + 1 >= totalPages}
            onClick={() => setPage((p) => p + 1)}
          >
            Next →
          </button>
        </div>
      )}

      <dialog
        ref={dialogRef}
        aria-labelledby="loan-details-title"
        onClose={() => setSelected(null)}
        className="w-full max-w-lg rounded-2xl border border-white/20 bg-midnight-900 p-6 text-white backdrop:bg-black/70"
      >
        {selected && (
          <>
            <h2 id="loan-details-title" className="text-xl font-bold">
              Loan details: {listingName(selected)}
            </h2>
            <dl className="my-6 space-y-3">
              <div>
                <dt>Collection</dt>
                <dd className="break-all">{selected.nftContract}</dd>
              </div>
              <div>
                <dt>Declared value</dt>
                <dd>${Number(selected.declaredPriceUsd) / 1e7}</dd>
              </div>
              <div>
                <dt>Maximum duration</dt>
                <dd>{selected.maxDurationDays} days</dd>
              </div>
              <div>
                <dt>Monthly interest</dt>
                <dd>
                  {selected.interestScheduleBps
                    .map((rate) => `${rate / 100}%`)
                    .join(", ")}
                </dd>
              </div>
              <div>
                <dt>Minimum collateral buffer</dt>
                <dd>{selected.minCollateralBufferBps / 100}%</dd>
              </div>
              {minimumCollateralValueUsd !== null && (
                <div>
                  <dt>Minimum collateral value (based on declared value)</dt>
                  <dd>${minimumCollateralValueUsd.toFixed(2)}</dd>
                </div>
              )}
            </dl>

            <div className="mb-5 space-y-2">
              <label
                htmlFor="collateral-currency"
                className="block font-medium"
              >
                Collateral currency
              </label>
              <select
                id="collateral-currency"
                value={collateralCurrency}
                onChange={(event) => {
                  setCollateralCurrency(event.target.value);
                  setCollateralAmount("");
                }}
                className="w-full rounded-xl border border-white/20 bg-midnight-900 px-4 py-3 text-white"
                required
              >
                {tokens.map((token) => (
                  <option key={token.address} value={token.address}>
                    {token.symbol}
                  </option>
                ))}
              </select>

              <label htmlFor="collateral-amount" className="block font-medium">
                Collateral amount{selectedToken ? ` (${selectedToken.symbol})` : ""}
              </label>
              <input
                id="collateral-amount"
                type="number"
                min="0"
                step="any"
                inputMode="decimal"
                value={collateralAmount}
                onChange={(event) => setCollateralAmount(event.target.value)}
                placeholder="Enter collateral amount"
                className="w-full rounded-xl border border-white/20 bg-midnight-900 px-4 py-3 text-white placeholder:text-white/70"
                required
              />
            </div>

            <div className="flex flex-wrap gap-3">
              <button
                type="button"
                onClick={() => void executeBorrow()}
                disabled={
                  isBorrowing ||
                  !selectedToken ||
                  collateralAmountInBaseUnits === null ||
                  collateralAmountInBaseUnits <= 0n
                }
                className="rounded-xl bg-brand-500 px-4 py-2 text-white hover:bg-brand-600 disabled:cursor-not-allowed disabled:opacity-50"
              >
                {isBorrowing ? "Borrowing…" : "Borrow"}
              </button>
              <button
                type="button"
                onClick={() => dialogRef.current?.close()}
                className="rounded-xl border border-white/20 px-4 py-2 text-white hover:bg-white/10"
              >
                Close details
              </button>
            </div>
          </>
        )}
      </dialog>
    </>
  );
}

// ── Page shell ─────────────────────────────────────────────────

function BorrowPageContent() {
  const { filters } = useLendingContext();
  // Collateral tokens the lending contract accepts (SUPPORTED_TOKENS, narrowed
  // to the on-chain whitelist). Shared by the token filter and the borrow form.
  const { tokens } = useSupportedTokens();
  return (
    <main className="lending-borrow-page">
      <header className="lending-page-header">
        <h1>Borrow against NFTs</h1>
        <p>Browse active lending offers and use your NFTs as collateral.</p>
      </header>

      <StatsBanner />
      <FilterBar tokens={tokens} />
      <BorrowListingsGrid
        key={`${filters.collection}-${filters.tokenType}`}
        tokens={tokens}
      />
    </main>
  );
}

export default function BorrowPage() {
  return (
    <LendingProvider>
      <BorrowPageContent />
    </LendingProvider>
  );
}
