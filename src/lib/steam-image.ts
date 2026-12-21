/** Hosts of Steam's UGC image service, which resizes on request. */
function isSteamUgcImageHost(host: string): boolean {
  return host === "images.steamusercontent.com" || /^steamuserimages(-[a-z])?\.akamaihd\.net$/.test(host);
}

/**
 * A Workshop preview at card size. Steam's image service fits the image
 * within 480×270 (no bars, never upscaled); full-size previews run to a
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
  return `${url}?imw=480&imh=270&ima=fit&impolicy=Letterbox`;
}
