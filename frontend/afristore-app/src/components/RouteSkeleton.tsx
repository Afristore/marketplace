// ─────────────────────────────────────────────────────────────
// components/RouteSkeleton.tsx — Shared skeletons for loading.tsx files
// ─────────────────────────────────────────────────────────────

function Shell({
  children,
  label,
}: {
  children: React.ReactNode;
  label: string;
}) {
  return (
    <div
      role="status"
      aria-busy="true"
      className="min-h-screen bg-midnight-950 pt-28 pb-20 px-4 sm:px-6 lg:px-8"
    >
      <span className="sr-only">{label}</span>
      <div className="mx-auto max-w-7xl">{children}</div>
    </div>
  );
}

const bar = "rounded-lg bg-white/5 animate-pulse";

/** Heading plus a grid of artwork cards (explore, auctions). */
export function CardGridSkeleton({ label }: { label: string }) {
  return (
    <Shell label={label}>
      <div className={`${bar} h-10 w-64 mb-3`} />
      <div className={`${bar} h-5 w-96 max-w-full mb-10`} />
      <div className="grid gap-6 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
        {Array.from({ length: 8 }, (_, i) => (
          <div
            key={i}
            className="rounded-2xl bg-white/5 border border-white/10 overflow-hidden animate-pulse"
          >
            <div className="aspect-square bg-white/10" />
            <div className="p-4 space-y-3">
              <div className="h-5 w-3/4 rounded bg-white/10" />
              <div className="h-4 w-1/2 rounded bg-white/10" />
            </div>
          </div>
        ))}
      </div>
    </Shell>
  );
}

/** Artwork image beside a details panel (listings/[id]). */
export function DetailSkeleton({ label }: { label: string }) {
  return (
    <Shell label={label}>
      <div className="grid gap-10 lg:grid-cols-2">
        <div className="aspect-square rounded-3xl bg-white/5 animate-pulse" />
        <div className="space-y-4">
          <div className={`${bar} h-10 w-3/4`} />
          <div className={`${bar} h-5 w-1/3`} />
          <div className={`${bar} h-32 w-full`} />
          <div className={`${bar} h-14 w-full`} />
        </div>
      </div>
    </Shell>
  );
}

/** Stat tiles plus a table-like block (dashboard). */
export function DashboardSkeleton({ label }: { label: string }) {
  return (
    <Shell label={label}>
      <div className={`${bar} h-10 w-56 mb-8`} />
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4 mb-8">
        {Array.from({ length: 4 }, (_, i) => (
          <div key={i} className={`${bar} h-28`} />
        ))}
      </div>
      <div className={`${bar} h-80 w-full`} />
    </Shell>
  );
}
