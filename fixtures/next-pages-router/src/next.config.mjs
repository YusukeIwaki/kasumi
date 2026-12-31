/** @type {import('next').NextConfig} */
export default {
  reactStrictMode: true,
  poweredByHeader: false,
  // A fixed id keeps the paths under /_next/data stable between builds.
  generateBuildId: () => "fixture",
  // The repository's own lockfile is not this app's.
  turbopack: { root: import.meta.dirname },
};
