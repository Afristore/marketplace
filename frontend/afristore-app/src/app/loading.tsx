// ─────────────────────────────────────────────────────────────
// app/loading.tsx — Shared route loading fallback
// ─────────────────────────────────────────────────────────────

export default function Loading() {
  return (
    <div
      role="status"
      aria-live="polite"
      className="min-h-screen bg-midnight-950 flex items-center justify-center"
    >
      <div className="h-12 w-12 rounded-full border-4 border-white/10 border-t-brand-500 animate-spin" />
      <span className="sr-only">Loading…</span>
    </div>
  );
}
