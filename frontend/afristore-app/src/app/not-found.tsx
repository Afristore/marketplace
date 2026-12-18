import Link from "next/link";

export default function NotFound() {
  return (
    <div className="min-h-screen bg-midnight-950 text-white flex flex-col items-center justify-center p-4 text-center">
      <h1 className="text-3xl font-display font-bold mb-3">Page not found</h1>
      <p className="text-white/60 mb-10 max-w-md">
        The page you are looking for does not exist or has moved.
      </p>
      <Link
        href="/"
        className="px-8 py-3 rounded-xl bg-brand-500 text-white font-bold hover:bg-brand-600 transition-all"
      >
        Back to Home
      </Link>
    </div>
  );
}
