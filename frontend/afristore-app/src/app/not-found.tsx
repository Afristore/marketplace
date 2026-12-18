// ─────────────────────────────────────────────────────────────
// app/not-found.tsx — Shared 404 page
// ─────────────────────────────────────────────────────────────

import Link from "next/link";
import { Compass, Home } from "lucide-react";

export default function NotFound() {
  return (
    <div className="min-h-screen bg-midnight-950 text-white flex flex-col items-center justify-center p-4 text-center">
      <div className="w-20 h-20 bg-brand-500/10 rounded-full flex items-center justify-center mb-6">
        <Compass size={40} className="text-brand-400" />
      </div>
      <h2 className="text-3xl font-display font-bold mb-3">Page not found</h2>
      <p className="text-white/60 mb-10 max-w-md">
        We couldn&apos;t find what you were looking for. It may have been moved
        or never existed.
      </p>
      <div className="flex flex-col sm:flex-row gap-4">
        <Link
          href="/explore"
          className="px-8 py-3 rounded-xl bg-brand-500 text-white font-bold hover:bg-brand-600 transition-all flex items-center gap-2 shadow-lg shadow-brand-500/20"
        >
          <Compass size={18} />
          Explore Art
        </Link>
        <Link
          href="/"
          className="px-8 py-3 rounded-xl bg-white/5 text-white font-bold hover:bg-white/10 transition-all border border-white/10 flex items-center gap-2"
        >
          <Home size={18} />
          Back to Home
        </Link>
      </div>
    </div>
  );
}
