export default function RouteLoading() {
  return (
    <div
      role="status"
      aria-live="polite"
      className="min-h-screen bg-midnight-950 text-white flex items-center justify-center"
    >
      <span className="sr-only">Loading</span>
      <div className="w-64 h-8 rounded-xl bg-white/5 animate-pulse" aria-hidden="true" />
    </div>
  );
}
