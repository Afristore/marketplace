"use client";

import { useEffect } from "react";
import Link from "next/link";

export default function RouteError({
  error,
  reset,
}: {
  error: Error & { digest?: string };
  reset: () => void;
}) {
  useEffect(() => {
    console.error("Route error:", error);
  }, [error]);

  return (
    <div
      role="alert"
      className="min-h-screen bg-midnight-950 text-white flex flex-col items-center justify-center p-4 text-center"
    >
      <h2 className="text-3xl font-display font-bold mb-3">Something went wrong</h2>
      <p className="text-white/60 mb-10 max-w-md">
        This page could not be loaded. It may be a temporary connection issue.
      </p>
      <div className="flex flex-col sm:flex-row gap-4">
        <button
          onClick={reset}
          className="px-8 py-3 rounded-xl bg-brand-500 text-white font-bold hover:bg-brand-600 transition-all"
        >
          Try Again
        </button>
        <Link
          href="/"
          className="px-8 py-3 rounded-xl bg-white/5 text-white font-bold hover:bg-white/10 transition-all border border-white/10"
        >
          Back to Home
        </Link>
      </div>
      {error.digest && (
        <p className="mt-8 text-[10px] font-mono text-white/20 uppercase tracking-widest">
          Error ID: {error.digest}
        </p>
      )}
    </div>
  );
}
