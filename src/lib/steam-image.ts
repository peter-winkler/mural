/** Hosts of Steam's UGC image service, which resizes on request. */
function isSteamUgcImageHost(host: string): boolean {
  return host === "images.steamusercontent.com" || /^steamuserimages(-[a-z])?\.akamaihd\.net$/.test(host);
}

/**
 * A Workshop preview at card size. Steam's image service fits the image
 * within 640×640, keeping its aspect (never upscaled); full-size previews run to a
 * megabyte. Other URLs, and ones already carrying a query, are left alone.
 */
export function steamThumbnailUrl(url: string): string {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return url;
  }
  if (!isSteamUgcImageHost(parsed.hostname) || parsed.search) return url;
  return `${url}?imw=640&imh=640&ima=fit`;
}
