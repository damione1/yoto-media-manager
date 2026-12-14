export const canonicalOrigin = "https://spool.damiengoehrig.ca";

export const redirectedHosts = new Set(["spool.damien-goehrig.workers.dev"]);

export function isRedirectedHost(hostname) {
  return redirectedHosts.has(hostname)
    || /^[a-z0-9-]+-spool\.damien-goehrig\.workers\.dev$/.test(hostname);
}

const developmentHosts = new Set(["localhost", "127.0.0.1"]);

// Only a local preview may override the public origin, so a stale SITE_URL
// build variable can never publish another domain as canonical.
export function buildOrigin(value = canonicalOrigin) {
  const url = new URL(value);
  return developmentHosts.has(url.hostname) ? url.origin : canonicalOrigin;
}
